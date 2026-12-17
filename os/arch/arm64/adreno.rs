//! Passive identification only. A matching FDT is not a GPU power or DMA grant.
#[derive(Default)]
pub struct Resources(u16);

impl Resources {
    pub fn property(&mut self, parent: &[u8], node: &[u8], name: &[u8], value: &[u8]) {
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
        if self.0 & flag != 0 {
            self.0 |= 1 << 15;
        }
        self.0 |= flag;
    }

    pub fn bits(&self) -> u16 {
        self.0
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
        r.property(b"soc", node, b"qcom,chipid", &0x06010000u32.to_be_bytes());
        r.property(b"other", node, b"qcom,chipid", &chip);
        r.property(b"soc", node, b"reg", &[0; 4]);
        r.property(b"soc", node, b"status", b"disabled\0");
        assert_eq!(r.bits(), 0);
        r.property(b"soc", node, b"qcom,chipid", &chip);
        assert_eq!(r.bits(), 1);
        r.property(b"soc", node, b"qcom,chipid", &chip);
        assert_ne!(r.bits() & 0x8000, 0);
    }
}
