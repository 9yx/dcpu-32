//! Admission for the two-service boot profile (console, POSIX, then apps).
//! Keep native-width arguments until admission so truncation cannot grant access.
use dcpu32_os_abi::{
    process::{SCHEDULING_INFO, SCHED_DEFERRED_CPU, READ_ARGUMENTS, RECEIVE_PROCESS_EVENT, SCHED_YIELD, SNAPSHOT},
    signal::{CANCEL_DEFERRED, KILL, KILL_GROUP_OTHERS, SIGACTION, SIGMASK, SIGPENDING, SIGRAISE, SIGWAIT_INFO},
    PROCESS_CPU_CLOCK, TIMER_CREATE, TIMER_GETOVERRUN, SIGEV_THREAD,
    CLOCK_REALTIME_US, CLOCK_SLEEP_US, DEFER_REPLY, EXEC_CALLER, FORK_CALLER, GETPGID, GETSID, NICE_ADJUST,
    PRIO_ADJUST, PRIO_GET, PRIO_SET, PROCESS_USAGE, RECEIVE_EVENT, SETPGID, WAITPID,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Admission {
    Dispatch,
    Deny(u32),
    InvalidBootCall,
}

/// All three server receives select a caller address space on delivery.
pub fn is_receive(op: u32) -> bool {
    matches!(op, 2 | RECEIVE_EVENT | RECEIVE_PROCESS_EVENT)
}

pub fn admit(slot: u32, call: u64, a: u64, b: u64, application_group: bool) -> Admission {
    use Admission::*;
    let unsupported = if slot < 2 { InvalidBootCall } else { Deny(38) }; // ENOSYS
    let Ok(call) = u32::try_from(call) else { return unsupported };
    match (slot, call) {
        (0, 1 | WAITPID) => Dispatch,
        (1, op) if is_receive(op) => Dispatch,
        (1, SCHEDULING_INFO) if a == u64::from(SCHED_DEFERRED_CPU) && b <= u32::MAX as u64 => Dispatch,
        (1, CLOCK_REALTIME_US | 3 | FORK_CALLER | EXEC_CALLER | DEFER_REPLY | CANCEL_DEFERRED) => Dispatch,
        (0 | 1, _) => InvalidBootCall,
        // This profile has no SIGEV_THREAD notification worker.
        (_, TIMER_CREATE..=TIMER_GETOVERRUN | PROCESS_CPU_CLOCK) if a > u32::MAX as u64 || b > u32::MAX as u64 => Deny(22),
        (_, TIMER_CREATE) if b == u64::from(SIGEV_THREAD) => Deny(95),
        (_, TIMER_CREATE..=TIMER_GETOVERRUN | PROCESS_CPU_CLOCK) => Dispatch,
        (_, 0 | 1 | WAITPID | GETPGID | GETSID | SIGACTION | SIGMASK | SIGPENDING | SIGRAISE
            | CLOCK_SLEEP_US | SIGWAIT_INFO | PROCESS_USAGE | PRIO_GET | PRIO_SET | NICE_ADJUST
            | PRIO_ADJUST | SNAPSHOT | READ_ARGUMENTS | SCHED_YIELD) => Dispatch,
        // An app may create its own job, never move either boot task.
        (_, SETPGID) if a == 0 && b == 0 => Dispatch,
        (_, KILL | KILL_GROUP_OTHERS) if a == 0 && application_group => Dispatch,
        (_, KILL) if b == 0 || (a as i32) > 2 => Dispatch,
        (_, SETPGID | KILL | KILL_GROUP_OTHERS) => Deny(1), // EPERM
        _ => unsupported,
    }
}

fn application_svc(esr: u64, pc: u64) -> bool {
    esr == 0x56000000 && (0x42001004..=0x42200000).contains(&pc)
}

pub fn register_call(esr: u64, pc: u64, call: u64, destination: u64) -> bool {
    application_svc(esr, pc) && call == 1 && destination == u64::from(dcpu32_os_abi::SERVER_PID)
}

#[test]
fn early_message_checks_native_destination_and_operation() {
    let pid = u64::from(dcpu32_os_abi::SERVER_PID);
    assert!(register_call(0x56000000, 0x42001004, 1, pid));
    assert!(!register_call(0x56000000, 0x42001004, 1, pid | 1 << 32));
    assert!(!register_call(0x56000000, 0x42001004, 1 << 32 | 1, pid));
    assert!(!register_call(0x56000001, 0x42001004, 1, pid));
    assert!(!register_call(0x56000000, 0x40500004, 1, pid));
}

/// A detached task may be offered only for an unfiltered native yield.
pub fn yield_request(esr: u64, pc: u64, call: u64, allowed: bool) -> bool {
    allowed && application_svc(esr, pc) && call == u64::from(SCHED_YIELD)
}

pub fn local_yield(esr: u64, pc: u64, call: u64, allowed: bool, ran_peer: bool) -> bool {
    ran_peer && yield_request(esr, pc, call, allowed)
}

#[test]
fn yield_requires_a_peer_and_an_unfiltered_native_application_call() {
    let op = u64::from(SCHED_YIELD);
    let check = |pc, call, allowed, ran| local_yield(0x56000000, pc, call, allowed, ran);
    assert!(check(0x42001004, op, true, true));
    assert!(!check(0x42001004, op, true, false));
    assert!(!check(0x42001004, op, false, true));
    assert!(!check(0x42001004, op | 1 << 32, true, true));
    assert!(!check(0x40500004, op, true, true));
    assert!(!local_yield(u64::MAX, 0x42001004, op, true, true));
}

/// A timed worker may return unfiltered self data or an unconditional error.
/// All other calls need the coordinator, including queries about another PID.
pub fn local_reply(esr: u64, pc: u64, call: u64, a: u64, b: u64, ids: Option<[u32; 2]>,
                   clock: impl FnOnce(u32) -> Option<[u32; 4]>)
    -> Option<Result<[u32; 4], u32>>
{
    if !application_svc(esr, pc) { return None; }
    match (admit(2, call, a, b, false), admit(2, call, a, b, true)) {
        (Admission::Deny(x), Admission::Deny(y)) if x == y => Some(Err(x)),
        (Admission::Dispatch, Admission::Dispatch) if a == 0 => match call as u32 {
            GETPGID => Some(Ok([ids?[0], 0, 0, 0])),
            GETSID => Some(Ok([ids?[1], 0, 0, 0])),
            PROCESS_CPU_CLOCK if ids.is_some() => clock(b as u32).map(Ok),
            _ => None,
        },
        _ => None,
    }
}

#[test]
fn worker_denials_require_an_unambiguous_application_svc() {
    let check = |op, a, b| local_reply(0x56000000, 0x42001004, op, a, b, Some([17, 8]),
        |kind| Some([42, 1, 8, kind]));
    assert_eq!(check(1 << 32 | 1, 0, 0), Some(Err(38)));
    assert_eq!(check(GETPGID as u64, 0, 0), Some(Ok([17, 0, 0, 0])));
    assert_eq!(check(GETSID as u64, 0, 0), Some(Ok([8, 0, 0, 0])));
    let clock = u64::from(PROCESS_CPU_CLOCK);
    assert_eq!(check(clock, 0, 0), Some(Ok([42, 1, 8, 0])));
    assert_eq!(check(clock, 8, 0), None);
    assert_eq!(check(clock, 1 << 32, 0), Some(Err(22)));
    assert_eq!(check(clock, 0, 1 << 32), Some(Err(22)));
    assert_eq!(local_reply(0x56000000, 0x42001004, clock, 0, 0, None, |_| unreachable!()), None);
    assert_eq!(check(GETSID as u64, 1, 0), None);
    assert_eq!(check(GETPGID as u64, 1 << 32, 0), None);
    assert_eq!(check(1 << 32 | GETPGID as u64, 0, 0), Some(Err(38)));
    assert_eq!(local_reply(0x56000000, 0x42001004, GETSID as u64, 0, 0, None, |_| None), None);
    assert_eq!(check(KILL_GROUP_OTHERS as u64, 0, 0), None);
    assert_eq!(check(SETPGID as u64, 1, 0), Some(Err(1)));
    assert_eq!(check(SCHED_YIELD as u64, 0, 0), None);
    assert_eq!(check(1, 0, 0), None);
    for esr in [u64::MAX, 0x56000001, 0x92000000] {
        assert_eq!(local_reply(esr, 0x42001004, u64::MAX, 0, 0, None, |_| None), None);
    }
    assert_eq!(local_reply(0x56000000, 0x40500004, u64::MAX, 0, 0, None, |_| None), None);
}

#[cfg(test)]
mod tests {
    use super::{admit, Admission::*};

    #[test]
    fn boot_roles_and_application_calls_are_disjoint_where_required() {
        for slot in 0..=2 {
            for op in 0..=120 {
                let allowed = match slot {
                    0 => matches!(op, 1 | 6),
                    1 => matches!(op, 2 | 3 | 5 | 7..=9 | 28 | 35 | 95),
                    _ => matches!(op, 0 | 1 | 6 | 14..=16 | 19..=22 | 26 | 34 | 49 | 51..=56 | 59 | 64..=68 | 70 | 85 | 102),
                };
                assert_eq!(admit(slot, op, 0, 0, false) == Dispatch, allowed, "{slot}/{op}");
            }
        }
        assert_eq!(admit(2, 51, 2, 2, false), Deny(95));
        assert_eq!(admit(2, 52, 1 << 32, 0, false), Deny(22));
        assert_eq!(admit(2, 85, 0, 1 << 32, false), Deny(22));
        assert_eq!(admit(1, 101, 7, 3, false), Dispatch);
        assert_eq!(admit(1, 101, 7, 1 << 32, false), InvalidBootCall);
        assert_eq!(admit(1, 101, 1 << 32 | 7, 3, false), InvalidBootCall);
        assert_eq!(admit(2, 101, 7, 3, false), Deny(38));
        assert_eq!(admit(1, 1 << 32 | 95, 0, 0, false), InvalidBootCall);
        assert_eq!(admit(0, 2, 0, 0, false), InvalidBootCall);
        assert_eq!(admit(2, 1 << 32 | 1, 0, 0, true), Deny(38));
    }

    #[test]
    fn job_control_protects_the_boot_pair() {
        for op in [26, 106] {
            for pid in [0, 1, 2, u32::MAX as u64] {
                assert_eq!(admit(2, op, pid, 9, false), Deny(1));
            }
            assert_eq!(admit(2, op, 0, 9, true), Dispatch);
        }
        assert_eq!(admit(2, 26, 1, 0, false), Dispatch);
        assert_eq!(admit(2, 26, 3, 9, false), Dispatch);
        assert_eq!(admit(2, 15, 0, 1, false), Deny(1));
        assert_eq!(admit(2, 15, 1 << 32, 0, false), Deny(1));
    }
}
