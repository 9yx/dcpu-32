//! GICv3 distributor sequencing with a single writer and masked local IRQs.
const ARE: u32 = 1 << 4;
const DS: u32 = 1 << 6;
const GROUP1: u32 = 1 << 1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Policy { Reversible, UntilReset }

/// Return a settled control register. A timeout must not be followed by
/// another write while the previous update is still pending.
pub trait Distributor {
    fn settled(&mut self) -> Option<u32>;
    fn write(&mut self, value: u32);
}

pub struct Route(u32);

/// After ARE becomes visible on TB128FU the inherited, masked CPU 0
/// sources can be pending. Leave them pending and disabled throughout.
pub fn worker_coordinator_idle([enabled, pending, active, config]: [u32; 4]) -> bool {
    enabled == 0 && active == 0 && config == 0 && matches!(pending, 0 | 0x0828_0000)
}

impl Route {
    pub fn prepare(port: &mut impl Distributor, policy: Policy) -> Option<Self> {
        let initial = port.settled()?;
        // Only known, quiescent profiles. Preserve DS and never clear ARE.
        if initial & !(DS | ARE) != 0 { return None; }
        let quiet = initial | ARE;
        if initial != quiet {
            if policy == Policy::Reversible { return None; }
            port.write(quiet);
            if port.settled()? != quiet { return None; }
        }
        Some(Self(quiet))
    }

    pub fn enable(&self, port: &mut impl Distributor) -> bool {
        if port.settled() != Some(self.0) { return false; }
        port.write(self.0 | GROUP1);
        if port.settled() == Some(self.0 | GROUP1) { return true; }
        self.disable(port);
        false
    }

    pub fn disable(&self, port: &mut impl Distributor) -> bool {
        match port.settled() {
            Some(v) if v == self.0 => true,
            Some(v) if v == self.0 | GROUP1 => {
                port.write(self.0);
                port.settled() == Some(self.0)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Policy::*;

    #[test]
    fn masked_lenovo_sources_do_not_require_acknowledgement() {
        assert!(worker_coordinator_idle([0; 4]));
        let masked = [0, 0x0828_0000, 0, 0];
        assert!(worker_coordinator_idle(masked));
        for i in 0..4 {
            let mut changed = masked;
            changed[i] |= 1;
            assert!(!worker_coordinator_idle(changed));
        }
    }

    #[derive(Default)]
    struct Fake {
        ctl: u32,
        writes: Vec<u32>,
        ignore: Option<u32>,
        timeout: bool,
        delay_group: bool,
    }

    impl Distributor for Fake {
        fn settled(&mut self) -> Option<u32> {
            if core::mem::take(&mut self.timeout) { None } else { Some(self.ctl) }
        }
        fn write(&mut self, value: u32) {
            self.writes.push(value);
            self.timeout = self.delay_group && value & GROUP1 != 0;
            if self.ignore != Some(value) { self.ctl = value; }
        }
    }

    #[test]
    fn affinity_is_separate_and_survives_shutdown() {
        for ctl in [0, DS, ARE, DS | ARE] {
            let mut d = Fake { ctl, ..Fake::default() };
            let route = Route::prepare(&mut d, UntilReset).unwrap();
            let quiet = ctl | ARE;
            assert_eq!(d.ctl, quiet);
            assert!(route.enable(&mut d));
            assert!(route.disable(&mut d));
            assert_eq!(d.ctl, quiet);
            let mut expected = Vec::new();
            if ctl != quiet { expected.push(quiet); }
            expected.extend([quiet | GROUP1, quiet]);
            assert_eq!(d.writes, expected);
        }
    }

    #[test]
    fn reject_unsafe_or_unconfirmed_transitions() {
        for ctl in [0, DS, 1, 2, 4, 8, 0x52, 1 << 31] {
            let mut d = Fake { ctl, ..Fake::default() };
            assert!(Route::prepare(&mut d, Reversible).is_none());
            if ctl & !DS != 0 { assert!(Route::prepare(&mut d, UntilReset).is_none()); }
            assert!(d.writes.is_empty());
        }
        let mut d = Fake { ignore: Some(ARE), ..Fake::default() };
        assert!(Route::prepare(&mut d, UntilReset).is_none());
        assert_eq!(d.writes, [ARE]);
    }

    #[test]
    fn delayed_group_confirmation_rolls_back_without_clearing_affinity() {
        let mut d = Fake { delay_group: true, ..Fake::default() };
        let route = Route::prepare(&mut d, UntilReset).unwrap();
        assert!(!route.enable(&mut d));
        assert_eq!(d.writes, [ARE, ARE | GROUP1, ARE]);
        assert_eq!(d.ctl, ARE);
    }

    #[test]
    fn recheck_before_forwarding_and_preserve_unowned_groups() {
        let mut d = Fake { ctl: ARE, ..Fake::default() };
        let route = Route::prepare(&mut d, Reversible).unwrap();
        d.ctl |= 1;
        assert!(!route.enable(&mut d));
        assert!(!route.disable(&mut d));
        assert!(d.writes.is_empty());
        d.ctl = ARE;
        d.ignore = Some(ARE | GROUP1);
        assert!(!route.enable(&mut d));
        assert_eq!(d.ctl, ARE);
        d.ignore = None;
        assert!(route.enable(&mut d));
        d.timeout = true;
        assert!(!route.disable(&mut d));
        assert_eq!(d.ctl, ARE | GROUP1);
        assert!(route.disable(&mut d));
    }
}
