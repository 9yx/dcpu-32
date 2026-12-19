//! TB128FU register ABI. Each operation has one immediate and one authorized boot role.
macro_rules! calls {
    ($($name:ident = $id:literal => $root:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        #[repr(u16)]
        pub enum BoardCall {
            $($name = $id,)+
        }

        impl BoardCall {
            pub(crate) fn decode(root: u32, op: u64) -> Option<Self> {
                match (root, op) {
                    $(($root, $id) => Some(Self::$name),)+
                    _ => None,
                }
            }
        }
    };
}

calls! {
    ClockSnapshot = 12 => 1,
    Prepare = 13 => 1,
    RpmQueues = 14 => 1,
    Link = 15 => 1,
    Vote = 16 => 1,
    RpmHeaders = 17 => 1,
    Cx = 18 => 1,
    Gx = 19 => 1,
    ClockTree = 20 => 1,
    ClockStart = 21 => 1,
    Sample = 22 => 1,
    Smmu = 23 => 1,
    Bank = 24 => 1,
    Stage = 25 => 0,
    Bind = 26 => 0,
    Route = 27 => 0,
    Start = 28 => 0,
    Snapshot = 29 => 0,
    Zap = 30 => 0,
    Fault = 31 => 0,
    Write = 32 => 0,
    Fill = 33 => 0,
    Health = 34 => 0,
    Battery = 35 => 0,
    BatteryPins = 36 => 0,
    BusDiagnostic = 37 => 0,
    HealthDiagnostic = 38 => 0,
    CoreStates = 39 => 0,
    CoreTest = 40 => 0,
    ChargerDiagnostic = 41 => 0,
    SmpTest = 42 => 0,
    ArmProcess = 43 => 0,
    ProcessResult = 44 => 0,
    MmuTest = 45 => 0,
    El0Test = 46 => 0,
    ArmChildTest = 47 => 0,
    ArmAppTest = 48 => 0,
    ArmMigration = 49 => 0,
    ArmPairTest = 50 => 0,
    ArmForkRun = 51 => 0,
    ArmSlotRun = 52 => 0,
    IrqInfo = 53 => 0,
    TimerTest = 54 => 0,
    IrqOnce = 55 => 0,
    UserIrqOnce = 56 => 0,
    BootIrq = 57 => 0,
    BootTimer = 58 => 0,
    BootPpi = 59 => 0,
    BootBorrow = 60 => 0,
    BootRoute = 61 => 0,
    BootWindow = 62 => 0,
    BootOnce = 63 => 0,
    WorkerProbe = 64 => 0,
    WorkerStats = 65 => 0,
    WorkerPower = 66 => 0,
    FullStats = 67 => 0,
    WorkerRuntime = 68 => 0,
    WorkerYields = 69 => 0,
    WorkerSteals = 70 => 0,
    BacklogSteals = 71 => 0,
    WorkerStarts = 72 => 0,
    RepeatSteals = 73 => 0,
    DetachedFrames = 74 => 0,
    Redispatched = 75 => 0,
    RedispatchedJobs = 76 => 0,
    PendingDispatch = 77 => 0,
}
