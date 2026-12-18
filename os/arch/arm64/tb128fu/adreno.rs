//! Passive identification only. A matching FDT is not a GPU power or DMA grant.
pub(crate) const ZAP: usize = 0x55615000;
pub(crate) const SMMU: usize = 0x059a_0000;
pub(crate) const SMMU_VOTE: usize = 0x0599_5000;
pub(crate) const GPU_BASE: usize = 0x0590_0000;
pub(crate) const GCC_GPU_PAGE: usize = 0x0143_6000;
pub(crate) const GPUCC_PAGE: usize = 0x0599_1000;
pub(crate) const RPM_TOC_PAGE: usize = 0x045f_6000;
pub(crate) const RPM_FIFO: usize = 0x045f_0000;
pub(crate) const APCS: usize = 0x0f11_1000;
pub(crate) const RPM_LINK: u32 = 1 << 30;
pub(crate) const RPM_READY: u32 = 1 << 29;
pub(crate) const GPUCC_READY: u32 = 1 << 28;
const CLOCKS: u16 = 1 << 13;
const CONTEXTS: u16 = 1 << 14;
const DUPLICATE: u16 = 1 << 15;
pub(crate) const IOMMU: &[u8] = b"qcom,kgsl-iommu@59a0000";
const GPU_CLOCK_NAMES: &[u8] =
    b"core_clk\0rbbmtimer_clk\0iface_clk\0ahb_clk\0mem_clk\0gmu_clk\0smmu_vote\0apb_pclk\0";

#[derive(Default)]
pub struct Resources<'a> {
    flags: u16,
    link_flags: u32,
    mbox: Option<&'a [u8]>,
    apcs: Option<&'a [u8]>,
    parent: Option<&'a [u8]>,
    level: Option<&'a [u8]>,
    rpm_reg: Option<&'a [u8]>,
    rpm_compat: Option<&'a [u8]>,
    rpm_handle: Option<&'a [u8]>,
    rpm_link: Option<&'a [u8]>,
    rpm_glink: Option<&'a [u8]>,
    cc_status: Option<&'a [u8]>,
    cx: Option<&'a [u8]>,
    gx: Option<&'a [u8]>,
    gx_parent: Option<&'a [u8]>,
    reset: Option<&'a [u8]>,
    reset_ref: Option<&'a [u8]>,
    clamp: Option<&'a [u8]>,
    clamp_ref: Option<&'a [u8]>,
    cx_wait: Option<&'a [u8]>,
    cx_status: Option<&'a [u8]>,
    gx_status: Option<&'a [u8]>,
    hw_ref: Option<&'a [u8]>,
    hw_ctrl: Option<&'a [u8]>,
    hw_reg: Option<&'a [u8]>,
    gpucc: Option<&'a [u8]>,
    clock_cells: Option<&'a [u8]>,
    clocks: Option<&'a [u8]>,
    names: Option<&'a [u8]>,
    gcc: Option<&'a [u8]>,
    smmu_clocks: Option<&'a [u8]>,
    smmu: Option<&'a [u8]>,
    iommu_cells: Option<&'a [u8]>,
    iommu_reg: Option<&'a [u8]>,
    user: Option<&'a [u8]>,
    secure: Option<&'a [u8]>,
    offset: Option<&'a [u8]>,
}

fn handle(value: Option<&[u8]>) -> Option<u32> {
    let n = u32::from_be_bytes(value?.try_into().ok()?);
    (n != 0 && n != u32::MAX).then_some(n)
}

impl<'a> Resources<'a> {
    pub fn property(&mut self, parent: &[u8], node: &[u8], name: &[u8], value: &'a [u8]) {
        // Resolve after traversal. Overlay application can renumber phandles.
        let slot = match (parent, node, name) {
            (b"soc", b"qcom,gdsc@599100c", b"parent-supply") => Some(&mut self.gx_parent),
            (b"soc", b"qcom,gdsc@599100c", b"sw-reset") => Some(&mut self.reset_ref),
            (b"soc", b"qcom,gdsc@599100c", b"domain-addr") => Some(&mut self.clamp_ref),
            (b"soc", b"syscon@5991008", b"phandle") => Some(&mut self.reset),
            (b"soc", b"syscon@5991508", b"phandle") => Some(&mut self.clamp),
            (b"soc", b"rpm-glink", b"mboxes") => Some(&mut self.mbox),
            (b"soc", b"mailbox@0f111000", b"phandle") => Some(&mut self.apcs),
            (b"soc", b"qcom,gdsc@599106c", b"parent-supply") => Some(&mut self.parent),
            (b"soc", b"memory@045f0000", b"reg") => Some(&mut self.rpm_reg),
            (b"soc", b"memory@045f0000", b"compatible") => Some(&mut self.rpm_compat),
            (b"soc", b"memory@045f0000", b"phandle") => Some(&mut self.rpm_handle),
            (b"soc", b"rpm-glink", b"qcom,rpm-msg-ram") => Some(&mut self.rpm_link),
            (b"soc", b"rpm-glink", b"compatible") => Some(&mut self.rpm_glink),
            (b"soc", b"qcom,gdsc@599106c", b"qcom,clk-dis-wait-val") => Some(&mut self.cx_wait),
            (b"soc", b"clock-controller@5990000", b"status") => Some(&mut self.cc_status),
            (b"soc", b"qcom,gdsc@599106c", b"reg") => Some(&mut self.cx),
            (b"soc", b"qcom,gdsc@599100c", b"reg") => Some(&mut self.gx),
            (b"soc", b"qcom,gdsc@599106c", b"status") => Some(&mut self.cx_status),
            (b"soc", b"qcom,gdsc@599100c", b"status") => Some(&mut self.gx_status),
            (b"soc", b"qcom,gdsc@599106c", b"hw-ctrl-addr") => Some(&mut self.hw_ref),
            (b"soc", b"syscon@5991540", b"phandle") => Some(&mut self.hw_ctrl),
            (b"soc", b"syscon@5991540", b"reg") => Some(&mut self.hw_reg),
            (b"soc", b"clock-controller@5990000", b"phandle") => Some(&mut self.gpucc),
            (b"soc", b"clock-controller@5990000", b"#clock-cells") => Some(&mut self.clock_cells),
            (b"soc", b"qcom,kgsl-3d0@5900000", b"clocks") => Some(&mut self.clocks),
            (b"soc", b"qcom,kgsl-3d0@5900000", b"clock-names") => Some(&mut self.names),
            (b"soc", b"clock-controller@1400000", b"phandle") => Some(&mut self.gcc),
            (b"soc", b"kgsl-smmu@0x59a0000", b"clocks") => Some(&mut self.smmu_clocks),
            (b"soc", b"kgsl-smmu@0x59a0000", b"phandle") => Some(&mut self.smmu),
            (b"soc", b"kgsl-smmu@0x59a0000", b"#iommu-cells") => Some(&mut self.iommu_cells),
            (b"soc", IOMMU, b"reg") => Some(&mut self.iommu_reg),
            (IOMMU, b"gfx3d_user", b"iommus") => Some(&mut self.user),
            (IOMMU, b"gfx3d_secure", b"iommus") => Some(&mut self.secure),
            (IOMMU, b"gfx3d_user", b"qcom,gpu-offset") => Some(&mut self.offset),
            _ => None,
        };
        if let Some(slot) = slot {
            if slot.replace(value).is_some() {
                self.flags |= DUPLICATE;
            }
            return;
        }
        let bit = match (parent, node, name) {
            (b"soc", b"qcom,kgsl-3d0@5900000", b"qcom,chipid")
                if value == 0x06010001u32.to_be_bytes() =>
            {
                0
            }
            (b"soc", b"qcom,kgsl-3d0@5900000", b"reg")
                if value.starts_with(&0x05900000_00090000u64.to_be_bytes()) =>
            {
                1
            }
            (b"soc", b"qcom,kgsl-3d0@5900000", b"compatible")
                if value.starts_with(b"qcom,kgsl-3d0\0") =>
            {
                2
            }
            (b"soc", b"qcom,kgsl-3d0@5900000", b"status")
                if matches!(value, b"ok\0" | b"okay\0") =>
            {
                3
            }
            (b"soc", b"clock-controller@5990000", b"compatible")
                if value.starts_with(b"qcom,khaje-gpucc\0") =>
            {
                4
            }
            (b"soc", b"clock-controller@5990000", b"reg")
                if value == 0x05990000_00009000u64.to_be_bytes() =>
            {
                5
            }
            (b"soc", b"kgsl-smmu@0x59a0000", b"compatible") if value == b"qcom,qsmmu-v500\0" => 6,
            (b"soc", b"kgsl-smmu@0x59a0000", b"reg")
                if value.starts_with(&0x059a0000_00010000u64.to_be_bytes()) =>
            {
                7
            }
            (b"soc", b"kgsl-smmu@0x59a0000", b"status") if matches!(value, b"ok\0" | b"okay\0") => {
                8
            }
            (b"soc", b"qcom,kgsl-hyp", b"qcom,firmware-name") if value == b"a610_zap\0" => 9,
            (b"soc", b"qcom,kgsl-hyp", b"qcom,pas-id") if value == 13u32.to_be_bytes() => 10,
            (b"reserved-memory", b"gpu_region@55615000", b"no-map") if value.is_empty() => 11,
            (b"reserved-memory", b"gpu_region@55615000", b"reg")
                if value == 0x55615000_0000000000002000u128.to_be_bytes() =>
            {
                12
            }
            _ => return,
        };
        let flag = 1 << bit;
        if self.flags & flag != 0 {
            self.flags |= DUPLICATE;
        }
        self.flags |= flag;
    }

    pub fn rpm_property(&mut self, path: &[&[u8]], name: &[u8], value: &'a [u8]) {
        let bit = match (path, name, value) {
            ([b"mailbox@0f111000"], b"reg", b"\x0f\x11\x10\x00\x00\x00\x10\x00") => 0,
            ([b"mailbox@0f111000"], b"compatible", b"qcom,bengal-apcs-hmss-global\0") => 1,
            ([b"mailbox@0f111000"], b"#mbox-cells", b"\0\0\0\x01") => 2,
            ([b"qcom,rpm-smd"], b"rpm-channel-name", b"rpm_requests\0") => 3,
            ([b"qcom,rpm-smd", b"rpm-regulator-smpa3"], b"qcom,resource-name", b"rwcx\0") => 4,
            ([b"qcom,rpm-smd", b"rpm-regulator-smpa3"], b"qcom,resource-id", b"\0\0\0\0") => 5,
            ([b"qcom,rpm-smd", b"rpm-regulator-smpa3", b"regulator-s3-level"], b"phandle", _) => {
                self.level = Some(value);
                6
            }
            (
                [b"qcom,rpm-smd", b"rpm-regulator-smpa3", b"regulator-s3-floor-level"],
                b"qcom,use-voltage-floor-level",
                b"",
            ) => 7,
            (
                [b"qcom,rpm-smd", b"rpm-regulator-smpa3", b"regulator-s3-floor-level"],
                b"regulator-name",
                b"pm6125_s3_floor_level\0",
            ) => 8,
            ([b"qcom,rpm-smd", b"rpm-regulator-smpa3"], b"status", b"okay\0" | b"ok\0") => 9,
            (
                [b"qcom,rpm-smd", b"rpm-regulator-smpa3", b"regulator-s3-floor-level"],
                b"qcom,set",
                b"\0\0\0\x03",
            ) => 10,
            (
                [b"mailbox@0f111000" | b"rpm-glink" | b"qcom,rpm-smd"]
                | [b"qcom,rpm-smd", b"rpm-regulator-smpa3", b"regulator-s3-level" | b"regulator-s3-floor-level"],
                b"status",
                state,
            ) if !matches!(state, b"ok\0" | b"okay\0") => 15,
            ([b"kgsl-smmu@0x59a0000"], b"qcom,skip-init", b"") => 18,
            ([b"kgsl-smmu@0x59a0000"], b"clock-names",
                b"gcc_gpu_memnoc_gfx\0gcc_gpu_snoc_dvm_gfx\0gpu_cc_ahb\0gpu_cc_hlos1_vote_gpu_smmu_clk\0") => 19,
            ([b"clock-controller@1400000"], b"reg", b"\x01\x40\0\0\0\x1f\0\0") => 16,
            ([b"clock-controller@1400000"], b"compatible", b"qcom,khaje-gcc\0syscon\0") => 17,
            ([b"clock-controller@1400000"], b"status", state)
                if !matches!(state, b"ok\0" | b"okay\0") => 15,
            ([b"syscon@5991008"], b"reg", b"\x05\x99\x10\x08\0\0\0\x04") => 11,
            ([b"syscon@5991508"], b"reg", b"\x05\x99\x15\x08\0\0\0\x04") => 12,
            ([b"qcom,gdsc@599106c"], b"qcom,gds-timeout", b"\0\0\x01\xf4") => 13,
            ([b"syscon@5991008" | b"syscon@5991508" | b"syscon@5991540"], b"status", state)
                if !matches!(state, b"ok\0" | b"okay\0") => 15,
            _ => return,
        };
        if self.link_flags & (1 << bit) != 0 {
            self.link_flags |= 1 << 15;
        }
        self.link_flags |= 1 << bit;
    }

    fn smmu_clock_links(&self) -> bool {
        let (Some(gcc), Some(gpu), Some(list)) =
            (handle(self.gcc), handle(self.gpucc), self.smmu_clocks) else { return false };
        gcc != gpu && list.len() == 32 && list.chunks_exact(4)
            .zip([gcc, 90, gcc, 91, gpu, 3, gpu, 14])
            .all(|(cell, wanted)| cell == wanted.to_be_bytes())
    }

    pub fn board_flags(&self) -> u32 {
        let bits = self.bits();
        let enabled = |s: Option<&[u8]>| matches!(s, Some(b"ok\0" | b"okay\0"));
        let mut flags = u32::from(bits) << 8;
        if bits == 0x7fff
            && (self.cc_status.is_none() || enabled(self.cc_status))
            && handle(self.cx_wait) == Some(8)
            && enabled(self.cx_status)
            && enabled(self.gx_status)
            && self.cx == Some(&0x0599106c_00000004u64.to_be_bytes()[..])
            && self.gx == Some(&0x0599100c_00000004u64.to_be_bytes()[..])
            && self.hw_reg == Some(&0x05991540_00000004u64.to_be_bytes()[..])
            && handle(self.hw_ctrl).is_some()
            && self.hw_ref == self.hw_ctrl
        {
            flags |= GPUCC_READY;
            if self.rpm_reg == Some(&0x045f0000_00007000u64.to_be_bytes()[..])
                && self.rpm_compat == Some(b"qcom,rpm-msg-ram\0")
                && self.rpm_glink == Some(b"qcom,glink-rpm\0")
                && handle(self.rpm_handle).is_some()
                && self.rpm_link == self.rpm_handle
            {
                flags |= RPM_READY;
                if self.link_flags == 0xf3fff && self.smmu_clock_links()
                    && self.level == self.gx_parent
                    && handle(self.reset).is_some() && self.reset == self.reset_ref
                    && handle(self.clamp).is_some() && self.clamp == self.clamp_ref
                    && self.reset != self.clamp && self.reset != self.hw_ctrl && self.clamp != self.hw_ctrl
                    && handle(self.level).is_some()
                    && self.level == self.parent
                    && handle(self.apcs).is_some()
                    && self.mbox.is_some_and(|m| {
                        m.len() == 8 && Some(&m[..4]) == self.apcs && m[4..] == [0; 4]
                    })
                {
                    flags |= RPM_LINK;
                }
            }
        }
        flags
    }

    pub fn bits(&self) -> u16 {
        let mut flags = self.flags;
        if flags & DUPLICATE != 0 {
            return flags;
        }
        if let (Some(cc), Some(list)) = (handle(self.gpucc), self.clocks) {
            // The Khaje GPU has eight named one-cell clock specifiers.
            // Five belong to GPUCC, the rest are external clocks.
            if handle(self.clock_cells) == Some(1)
                && self.names == Some(GPU_CLOCK_NAMES)
                && list.len() == 8 * 8
                && list.chunks_exact(8).zip([12, 9, 0, 3, 0, 6, 14, 0]).all(
                    |(pair, id): (&[u8], u32)| {
                        let provider = handle(Some(&pair[..4]));
                        if id == 0 {
                            provider.is_some() && provider != Some(cc)
                        } else {
                            provider == Some(cc) && pair[4..] == id.to_be_bytes()
                        }
                    },
                )
            {
                flags |= CLOCKS;
            }
        }
        if let Some(smmu) = handle(self.smmu) {
            // Each context has exactly one <provider stream-id mask> tuple.
            let matches = |value: Option<&[u8]>, sid: u32, mask: u32| {
                value.is_some_and(|v| {
                    v.len() == 12
                        && v[..4] == smmu.to_be_bytes()
                        && v[4..8] == sid.to_be_bytes()
                        && v[8..] == mask.to_be_bytes()
                })
            };
            if Some(smmu) != handle(self.gpucc)
                && handle(self.iommu_cells) == Some(2)
                && self.iommu_reg == Some(&0x059a0000_00010000u64.to_be_bytes()[..])
                && self.offset == Some(&0xa8000u32.to_be_bytes()[..])
                && matches(self.user, 0, 1)
                && matches(self.secure, 2, 0)
            {
                flags |= CONTEXTS;
            }
        }
        flags
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_gpu_properties_only() {
        let mut r = Resources::default();
        let node = b"qcom,kgsl-3d0@5900000";
        let chip = 0x06010001u32.to_be_bytes();
        let other = 0x06010000u32.to_be_bytes();
        r.property(b"soc", node, b"qcom,chipid", &other);
        r.property(b"other", node, b"qcom,chipid", &chip);
        r.property(b"soc", node, b"reg", &[0; 4]);
        r.property(b"soc", node, b"status", b"disabled\0");
        assert_eq!(r.bits(), 0);
        r.property(b"soc", node, b"qcom,chipid", &chip);
        assert_eq!(r.bits(), 1);
        r.property(b"soc", node, b"qcom,chipid", &chip);
        assert_ne!(r.bits() & 0x8000, 0);
    }

    #[test]
    fn overlay_handles_and_split_contexts() {
        let mut r = Resources::default();
        let smmu = b"kgsl-smmu@0x59a0000";
        let cc = b"clock-controller@5990000";
        let gpu = b"qcom,kgsl-3d0@5900000";
        let cells = |v: &[u32]| v.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<_>>();
        let user = cells(&[71, 0, 1]);
        let secure = cells(&[71, 2, 0]);
        let clocks = cells(&[42, 12, 42, 9, 10, 18, 42, 3, 10, 90, 42, 6, 42, 14, 9, 8]);
        let offset = 0xa8000u32.to_be_bytes();
        let reg = 0x059a0000_00010000u64.to_be_bytes();
        r.property(IOMMU, b"gfx3d_user", b"iommus", &user);
        r.property(IOMMU, b"gfx3d_secure", b"iommus", &secure);
        r.property(IOMMU, b"gfx3d_user", b"qcom,gpu-offset", &offset);
        r.property(b"soc", IOMMU, b"reg", &reg);
        r.property(b"soc", gpu, b"clocks", &clocks);
        r.property(b"soc", gpu, b"clock-names", GPU_CLOCK_NAMES);
        assert_eq!(r.bits(), 0);
        r.property(b"soc", cc, b"#clock-cells", b"\0\0\0\x01");
        r.property(b"soc", cc, b"phandle", b"\0\0\0*");
        assert_eq!(r.bits(), CLOCKS);
        r.property(b"soc", smmu, b"#iommu-cells", b"\0\0\0\x02");
        r.property(b"soc", smmu, b"phandle", b"\0\0\0G");
        assert_eq!(r.bits(), CLOCKS | CONTEXTS);
        r.secure = Some(&user);
        assert_eq!(r.bits(), CLOCKS);
        r.secure = Some(&secure);
        r.clocks = Some(&clocks[..60]);
        assert_eq!(r.bits(), CONTEXTS);
        r.clocks = Some(&clocks);

        // The FDT report alone must never expose the GPUCC page.
        r.flags = 0x1fff;
        assert_eq!(r.board_flags(), 0x7fff00);
        let cx = 0x0599106c_00000004u64.to_be_bytes();
        let gx = 0x0599100c_00000004u64.to_be_bytes();
        let hw = 0x05991540_00000004u64.to_be_bytes();
        r.property(b"soc", b"qcom,gdsc@599106c", b"reg", &cx);
        r.property(b"soc", b"qcom,gdsc@599100c", b"reg", &gx);
        r.property(b"soc", b"qcom,gdsc@599106c", b"status", b"ok\0");
        r.property(b"soc", b"qcom,gdsc@599100c", b"status", b"okay\0");
        r.property(b"soc", b"syscon@5991540", b"reg", &hw);
        r.property(b"soc", b"syscon@5991540", b"phandle", b"\0\0\0X");
        r.property(b"soc", b"qcom,gdsc@599106c", b"hw-ctrl-addr", b"\0\0\0Y");
        assert_eq!(r.board_flags() & GPUCC_READY, 0);
        r.hw_ref = r.hw_ctrl;
        assert_eq!(r.board_flags() & GPUCC_READY, 0);
        r.property(
            b"soc",
            b"qcom,gdsc@599106c",
            b"qcom,clk-dis-wait-val",
            b"\0\0\0\x08",
        );
        assert_eq!(r.board_flags() & GPUCC_READY, GPUCC_READY);
        r.cc_status = Some(b"disabled\0");
        assert_eq!(r.board_flags() & GPUCC_READY, 0);
        r.flags = 0;
        r.property(b"soc", cc, b"phandle", b"\0\0\0*");
        assert_eq!(r.bits(), DUPLICATE);
    }
}
