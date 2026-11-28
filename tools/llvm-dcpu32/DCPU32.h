#pragma once
#include "llvm/MC/TargetRegistry.h"
#define GET_REGINFO_ENUM
#include "DCPU32GenRegisterInfo.inc"
#define GET_INSTRINFO_ENUM
#include "DCPU32GenInstrInfo.inc"
#define GET_SUBTARGETINFO_ENUM
#include "DCPU32GenSubtargetInfo.inc"

namespace llvm {
class FunctionPass;
class DCPU32TargetMachine;
FunctionPass *createDCPU32ISelDag(DCPU32TargetMachine &, CodeGenOptLevel);
void registerDCPU32MC(Target &);
void registerDCPU32AsmParser(Target &);
void registerDCPU32AsmPrinter(Target &);
} // namespace llvm
