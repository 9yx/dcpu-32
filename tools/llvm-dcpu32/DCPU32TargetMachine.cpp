#include "DCPU32TargetMachine.h"
#include "llvm/BinaryFormat/Dwarf.h"
#include "llvm/CodeGen/Passes.h"
#include "llvm/CodeGen/TargetLoweringObjectFileImpl.h"
#include "llvm/CodeGen/TargetPassConfig.h"
#include "llvm/Pass.h"

using namespace llvm;
#define DEBUG_TYPE "dcpu32-subtarget"
#define GET_SUBTARGETINFO_TARGET_DESC
#define GET_SUBTARGETINFO_CTOR
#include "DCPU32GenSubtargetInfo.inc"

DCPU32Subtarget::DCPU32Subtarget(const Triple &TT, StringRef CPU, StringRef FS,
                                 const TargetMachine &TM)
    : DCPU32GenSubtargetInfo(TT, CPU, CPU, FS), Instructions(*this), Frames(),
      Lowering(TM, *this) {
  ParseSubtargetFeatures(CPU, CPU, FS);
}

void DCPU32Subtarget::initLibcallLoweringInfo(LibcallLoweringInfo &Info) const {
  // LLVM has no built-in runtime table for this private triple. Name the
  // standard routines the guest may supply at static link time.
  using namespace RTLIB;
  for (auto Impl : {impl_memcpy,        impl_memmove,       impl_memset,
                    impl___divdi3,      impl___udivdi3,     impl___moddi3,
                    impl___umoddi3,     impl___multi3,      impl___divti3,
                    impl___udivti3,     impl___modti3,      impl___umodti3,
                    impl___mulodi4,     impl___muloti4,
                    impl_ceilf,         impl_ceil,          impl_floorf,
                    impl_floor,         impl_truncf,        impl_trunc,
                    impl_roundf,        impl_round,         impl_copysignf,
                    impl_copysign,      impl_fminf,         impl_fmin,
                    impl_fmaxf,         impl_fmax,
                    impl_fmaximum_numf, impl_fmaximum_num,
                    impl_fminimum_numf, impl_fminimum_num,
                    impl_fmaf,          impl_fma,          impl_fmodf,
                    impl_fmod,          impl_modff,        impl_modf,
                    impl_frexpf,        impl_frexp,
                    impl___addsf3,      impl___adddf3,      impl___subsf3,
                    impl___subdf3,      impl___mulsf3,
                    impl___muldf3,      impl___divsf3,      impl___divdf3,
                    impl___eqsf2,       impl___eqdf2,       impl___nesf2,
                    impl___nedf2,       impl___ltsf2,       impl___ltdf2,
                    impl___lesf2,       impl___ledf2,       impl___gtsf2,
                    impl___gtdf2,       impl___gesf2,       impl___gedf2,
                    impl___unordsf2,    impl___unorddf2,    impl___extendsfdf2,
                    impl___truncdfsf2,  impl___floatsisf,   impl___floatsidf,
                    impl___floatdisf,   impl___floatdidf,   impl___floatunsisf,
                    impl___floatunsidf, impl___floatundisf, impl___floatundidf,
                    impl___floattisf,   impl___floattidf,   impl___floatuntisf,
                    impl___floatuntidf,
                    impl___fixsfsi,     impl___fixdfsi,     impl___fixsfdi,
                    impl___fixdfdi,     impl___fixunssfsi,  impl___fixunsdfsi,
                    impl___fixunssfdi,  impl___fixunsdfdi,  impl___fixsfti,
                    impl___fixdfti,     impl___fixunssfti,  impl___fixunsdfti})
    Info.setLibcallImpl(RuntimeLibcallsInfo::getLibcallFromImpl(Impl), Impl);
}

namespace {
class DCPU32ObjectFile final : public TargetLoweringObjectFileELF {
public:
  void Initialize(MCContext &Ctx, const TargetMachine &TM) override {
    TargetLoweringObjectFileELF::Initialize(Ctx, TM);
    // FDE addresses use the same ABS32 relocation as all DCPU data pointers.
    FDECFIEncoding = dwarf::DW_EH_PE_absptr;
  }
};
} // namespace

DCPU32TargetMachine::DCPU32TargetMachine(const Target &T, const Triple &TT,
                                         StringRef CPU, StringRef FS,
                                         const TargetOptions &Options,
                                         std::optional<Reloc::Model> RM,
                                         std::optional<CodeModel::Model> CM,
                                         CodeGenOptLevel OL, bool JIT)
    : CodeGenTargetMachineImpl(T, "e-m:e-p:32:32-i64:64-n32-S128", TT, CPU, FS,
                               Options, RM.value_or(Reloc::Static),
                               CM.value_or(CodeModel::Small), OL),
      ObjectFile(std::make_unique<DCPU32ObjectFile>()),
      Subtarget(TT, CPU.empty() ? "generic" : CPU, FS, *this) {
  if (getRelocationModel() != Reloc::Static ||
      (getCodeModel() != CodeModel::Small && getCodeModel() != CodeModel::Large) ||
      JIT)
    report_fatal_error(
        "DCPU32 requires static relocation and the small or large code model");
  initAsmInfo();
}

namespace {
class PassConfig final : public TargetPassConfig {
public:
  using TargetPassConfig::TargetPassConfig;
  void addIRPasses() override {
    addPass(createAtomicExpandLegacyPass());
    TargetPassConfig::addIRPasses();
  }
  bool addInstSelector() override {
    addPass(createDCPU32ISelDag(getTM<DCPU32TargetMachine>(), getOptLevel()));
    return false;
  }
};
struct Registration {
  Target T;
  Registration() {
    TargetRegistry::RegisterTarget(T, "dcpu32", "DCPU-32 v1", "DCPU32",
                                   [](Triple::ArchType) { return false; });
    RegisterTargetMachine<DCPU32TargetMachine> TM(T);
    registerDCPU32MC(T);
    registerDCPU32AsmParser(T);
    registerDCPU32AsmPrinter(T);
  }
} Register;
} // namespace
TargetPassConfig *DCPU32TargetMachine::createPassConfig(PassManagerBase &PM) {
  return new PassConfig(*this, PM);
}
