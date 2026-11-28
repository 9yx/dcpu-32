#include "DCPU32TargetMachine.h"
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

DCPU32TargetMachine::DCPU32TargetMachine(const Target &T, const Triple &TT,
                                         StringRef CPU, StringRef FS,
                                         const TargetOptions &Options,
                                         std::optional<Reloc::Model> RM,
                                         std::optional<CodeModel::Model> CM,
                                         CodeGenOptLevel OL, bool JIT)
    : CodeGenTargetMachineImpl(T, "e-m:e-p:32:32-i64:64-n32-S128", TT, CPU, FS,
                               Options, RM.value_or(Reloc::Static),
                               CM.value_or(CodeModel::Small), OL),
      ObjectFile(std::make_unique<TargetLoweringObjectFileELF>()),
      Subtarget(TT, CPU.empty() ? "generic" : CPU, FS, *this) {
  if (getRelocationModel() != Reloc::Static ||
      getCodeModel() != CodeModel::Small || JIT)
    report_fatal_error(
        "DCPU32 requires static relocation and the small code model");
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
