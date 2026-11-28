include "llvm/Target/Target.td"
include "DCPU32RegisterInfo.td"
include "DCPU32InstrInfo.td"

defm : RemapAllTargetPseudoPointerOperands<GPR>;
def DCPU32InstrInfo : InstrInfo;
def : ProcessorModel<"generic", NoSchedModel, []>;
def DCPU32 : Target {
  let InstructionSet = DCPU32InstrInfo;
}
