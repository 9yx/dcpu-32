//! Passive identification only. A matching FDT is not a GPU power or DMA grant.
const CLOCKS: u16 = 1 << 13;
const CONTEXTS: u16 = 1 << 14;
const DUPLICATE: u16 = 1 << 15;
pub(crate) const IOMMU: &[u8] = b"qcom,kgsl-iommu@59a0000";
const GPU_CLOCK_NAMES: &[u8] =
    b"core_clk\0rbbmtimer_clk\0iface_clk\0ahb_clk\0mem_clk\0gmu_clk\0smmu_vote\0apb_pclk\0";

#[derive(Default)]
pub struct Resources<'a> {
    flags: u16,
    gpucc: Option<&'a [u8]>,
    clock_cells: Option<&'a [u8]>,
    clocks: Option<&'a [u8]>,
    names: Option<&'a [u8]>,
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
            (b"soc", b"clock-controller@5990000", b"phandle") => Some(&mut self.gpucc),
            (b"soc", b"clock-controller@5990000", b"#clock-cells") => Some(&mut self.clock_cells),
            (b"soc", b"qcom,kgsl-3d0@5900000", b"clocks") => Some(&mut self.clocks),
            (b"soc", b"qcom,kgsl-3d0@5900000", b"clock-names") => Some(&mut self.names),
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
        r.property(b"soc", cc, b"phandle", b"\0\0\0*");
        assert_eq!(r.bits(), DUPLICATE);
    }
}
