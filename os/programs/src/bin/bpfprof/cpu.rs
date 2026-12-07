use super::{map_rows, object_file, options::Options, timing::TimingReport, unwind::Image, write_all};
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use core::{cmp::Reverse, fmt::Write};
use dcpu32_user::{cpu_profile::{self, Sample}, time::{monotonic_micros, nanosleep, Timespec}, EAGAIN, EINTR};

type Rows = BTreeMap<String, u64>;
type Hash = [u32; 2];

fn field(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len())]
}

// A pathname can refer to another object by the time the reader runs.
// Only bytes matching the fingerprint recorded at capture time may supply names.
fn read_image(path: &[u8], hash: Hash) -> Option<Vec<u8>> {
    if path.is_empty() { return None; }
    let (bytes, _) = object_file::load(path).ok()?;
    (cpu_profile::image_hash(&bytes) == Some(hash)).then_some(bytes)
}

#[derive(Default)]
pub(super) struct Images {
    binaries: BTreeMap<Hash, Vec<u8>>,
    views: BTreeMap<(u32, Vec<u32>), Image>,
    modules: BTreeMap<u32, cpu_profile::Module>,
}

impl Images {
    pub fn prepare(data: Option<Vec<u8>>, paths: &[&[u8]]) -> Result<Self, u32> {
        let mut images = Self::default();
        if let Some(data) = data {
            if let Some(hash) = cpu_profile::image_hash(&data) { images.binaries.insert(hash, data); }
        }
        // A symbolized copy can outlive an unlinked image or an exited descendant.
        for &path in paths {
            let (bytes, _) = object_file::load(path)?;
            let hash = cpu_profile::image_hash(&bytes).ok_or(dcpu32_user::EINVAL)?;
            images.binaries.insert(hash, bytes);
        }
        Ok(images)
    }

    fn view(&mut self, target: u32, sample: &Sample) -> Result<&Image, u32> {
        let key = (sample.image_id, sample.modules.iter().copied().filter(|&id| id != 0).collect::<Vec<_>>());
        if !self.views.contains_key(&key) {
            if !self.binaries.contains_key(&sample.image_hash) {
                let exe = format!("/proc/{}/exe", sample.pid);
                let binary = read_image(exe.as_bytes(), sample.image_hash)
                    .or_else(|| read_image(field(&sample.command), sample.image_hash));
                if let Some(binary) = binary { self.binaries.insert(sample.image_hash, binary); }
            }
            let mut view = self.binaries.get(&sample.image_hash).and_then(|b| Image::parse(b).ok()).unwrap_or_default();
            for &id in &key.1 {
                if !self.modules.contains_key(&id) { self.modules.insert(id, cpu_profile::module(target, id)?); }
                let module = &self.modules[&id];
                if !self.binaries.contains_key(&module.image_hash) {
                    if let Some(bytes) = read_image(field(&module.path), module.image_hash) {
                        self.binaries.insert(module.image_hash, bytes);
                    }
                }
                if let Some(bytes) = self.binaries.get(&module.image_hash) {
                    let _ = view.add_module(bytes, module.bias);
                }
            }
            self.views.insert(key.clone(), view);
        }
        Ok(&self.views[&key])
    }
}

fn table(output: &mut String, header: &str, rows: &Rows) -> Result<(), u32> {
    output.push_str(header);
    let mut sorted: Vec<_> = rows.iter().collect();
    sorted.sort_unstable_by_key(|&(name, count)| (Reverse(*count), name));
    for (name, value) in sorted {
        writeln!(output, "{value} {name}").unwrap();
        if output.len() >= 8192 {
            write_all(2, output.as_bytes())?;
            output.clear();
        }
    }
    Ok(())
}

#[derive(Default)]
struct Profile {
    images: Images,
    functions: Rows,
    stacks: Rows,
    stack_time: Rows,
    time: Rows,
    threads: Rows,
    thread_time: Rows,
    source: Rows,
    source_stacks: Rows,
    timing: TimingReport,
    pcs: BTreeMap<u32, u64>,
    samples: u64,
    lost: u32,
    incomplete_maps: u64,
}

impl Profile {
    fn record(&mut self, target: u32, sample: &Sample) -> Result<(), u32> {
        let stack = sample.stack.get(..sample.stack_len as usize).ok_or(dcpu32_user::EIO)?;
        let image = self.images.view(target, sample)?;
        if sample.modules_lost != 0 { self.incomplete_maps += 1; }
        let frames = image.frames_with_fp(sample.pc, sample.link, sample.sp, sample.fp, stack);
        let label = |pc| image.name(pc)
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .unwrap_or_else(|| format!("[image {}]0x{pc:08x}", sample.image_id));
        let chain = frames.iter().rev().map(|&pc| label(pc)).collect::<Vec<_>>().join(";");
        if sample.event != 0 {
            self.timing.record(sample, &chain);
            return Ok(());
        }
        let name = label(sample.pc);
        let us = u64::from(sample.user_us);
        let thread = format!("{} {} {} {chain}", sample.pid, sample.tid, sample.image_id);
        let mut locations = Vec::new();
        let mut has_source = false;
        for (index, &pc) in frames.iter().enumerate().rev() {
            let inline = image.source_frames(pc);
            if inline.is_empty() {
                locations.push(label(pc));
            } else {
                has_source = true;
                if index == 0 { *self.source.entry(inline.join(";")).or_default() += 1; }
                locations.extend(inline);
            }
        }
        if has_source { *self.source_stacks.entry(locations.join(";")).or_default() += 1; }
        *self.functions.entry(name.clone()).or_default() += 1;
        *self.time.entry(name).or_default() += us;
        *self.stacks.entry(chain.clone()).or_default() += 1;
        *self.stack_time.entry(chain).or_default() += us;
        *self.threads.entry(thread.clone()).or_default() += 1;
        *self.thread_time.entry(thread).or_default() += us;
        *self.pcs.entry(sample.pc).or_default() += 1;
        self.samples += 1;
        Ok(())
    }

    fn print(&self, pid: u32, live: bool) -> Result<(), u32> {
        if live {
            write_all(2, format!("bpfprof: live PID {pid}, samples {} dropped {}\n", self.samples, self.lost).as_bytes())?;
        } else {
            write_all(2, format!("bpfprof: PID {pid}, cpu_samples {} dropped {}\n", self.samples, self.lost).as_bytes())?;
        }
        if self.incomplete_maps != 0 { write_all(2, format!("incomplete_module_samples {}\n", self.incomplete_maps).as_bytes())?; }
        self.timing.write()?;
        // Avoid yielding to the profiled tasks for every printed row.
        let mut output = String::new();
        if !self.source_stacks.is_empty() { table(&mut output, "STACK_SAMPLES SOURCE_INLINE\n", &self.source_stacks)?; }
        if !self.source.is_empty() { table(&mut output, "SELF_SAMPLES SOURCE_INLINE\n", &self.source)?; }
        table(&mut output, "SAMPLES PID TID IMAGE ROOT;...;LEAF\n", &self.threads)?;
        table(&mut output, "USER_US PID TID IMAGE ROOT;...;LEAF\n", &self.thread_time)?;
        table(&mut output, "SAMPLED_USER_US FUNCTION\n", &self.time)?;
        table(&mut output, "SAMPLED_USER_US ROOT;...;LEAF\n", &self.stack_time)?;
        table(&mut output, "SELF_SAMPLES FUNCTION\n", &self.functions)?;
        table(&mut output, "STACK_SAMPLES ROOT;...;LEAF\n", &self.stacks)?;
        write_all(2, output.as_bytes())
    }
}

pub(super) fn collect(stream: &mut cpu_profile::SampleStream, program: i32, map: i32, pid: u32, images: Images, options: &Options, signals: u32) -> Result<(), u32> {
    let mut profile = Profile { images, ..Profile::default() };
    let start = monotonic_micros()?;
    let mut deadline = start.saturating_add(options.interval_us);
    let mut stopped = false;
    loop {
        let empty = match stream.next(program, pid) {
            Ok((sample, lost)) => {
                profile.lost = lost;
                let Some(sample) = sample else { break; };
                profile.record(pid, &sample)?;
                false
            }
            Err(EINTR) => continue,
            Err(EAGAIN) => true,
            Err(error) => return Err(error),
        };
        if stream.has_pending() { continue; }
        let now = monotonic_micros()?;
        if !stopped && (options.duration_us.is_some_and(|us| now.saturating_sub(start) >= us)
            || dcpu32_user::signal::sigpending()? & signals != 0) {
            cpu_profile::stop(pid)?;
            stopped = true;
        }
        if now >= deadline && !stopped {
            profile.print(pid, true)?;
            deadline = now.saturating_add(options.interval_us);
        }
        if empty && !stopped {
            match nanosleep(Timespec::new(0, 5_000_000), None) {
                Ok(()) | Err(EINTR) => {}
                Err(error) => return Err(error),
            }
        }
    }
    let mut timing_keys = 0;
    for ([event, key], values) in map_rows::<2, 5>(map)? {
        if event == 0 {
            if profile.pcs.remove(&key) != Some(values[0]) || values[1..] != [0; 4] {
                return Err(dcpu32_user::EIO);
            }
        } else {
            if !profile.timing.matches(event, key, values) { return Err(dcpu32_user::EIO); }
            timing_keys += 1;
        }
    }
    if timing_keys != profile.timing.keys() || !profile.pcs.is_empty() { return Err(dcpu32_user::EIO); }
    profile.print(pid, false)
}
