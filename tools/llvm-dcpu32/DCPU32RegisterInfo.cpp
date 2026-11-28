#include "DCPU32RegisterInfo.h"
#include "DCPU32.h"
#include "DCPU32FrameLowering.h"
#include "DCPU32InstrInfo.h"
#include "llvm/ADT/BitVector.h"
#include "llvm/CodeGen/MachineFunction.h"
#include "llvm/CodeGen/MachineInstrBuilder.h"
#include "llvm/Support/MathExtras.h"

using namespace llvm;

#define GET_REGINFO_TARGET_DESC
#include "DCPU32GenRegisterInfo.inc"

DCPU32RegisterInfo::DCPU32RegisterInfo() : DCPU32GenRegisterInfo(DCPU32::L) {}

const MCPhysReg *
DCPU32RegisterInfo::getCalleeSavedRegs(const MachineFunction *) const {
  return CSR_SaveList;
}

const uint32_t *
DCPU32RegisterInfo::getCallPreservedMask(const MachineFunction &,
                                         CallingConv::ID) const {
  return CSR_Call_RegMask;
}

BitVector DCPU32RegisterInfo::getReservedRegs(const MachineFunction &MF) const {
  BitVector Reserved(getNumRegs());
  for (MCPhysReg R :
       {DCPU32::ZERO, DCPU32::TP, DCPU32::SP, DCPU32::L, DCPU32::EX})
    Reserved.set(R);
  if (MF.getSubtarget().getFrameLowering()->hasFP(MF))
    Reserved.set(DCPU32::R10);
  if (DCPU32FrameLowering::usesAlignedBase(MF))
    Reserved.set(DCPU32::R9);
  return Reserved;
}

Register DCPU32RegisterInfo::getFrameRegister(const MachineFunction &MF) const {
  return MF.getSubtarget().getFrameLowering()->hasFP(MF) ? DCPU32::R10
                                                         : DCPU32::SP;
}

bool DCPU32RegisterInfo::eliminateFrameIndex(MachineBasicBlock::iterator MI,
                                             int SPAdj, unsigned FIOp,
                                             RegScavenger *) const {
  MachineBasicBlock &MBB = *MI->getParent();
  MachineFunction &MF = *MBB.getParent();
  Register Base;
  int FI = MI->getOperand(FIOp).getIndex();
  auto Offset = MF.getSubtarget().getFrameLowering()->getFrameIndexReference(
      MF, FI, Base);
  int64_t Disp = Offset.getFixed() + MI->getOperand(FIOp + 1).getImm();
  if (Base == DCPU32::SP)
    Disp += SPAdj;
  if (!isInt<18>(Disp)) {
    const auto *TII =
        static_cast<const DCPU32InstrInfo *>(MF.getSubtarget().getInstrInfo());
    TII->addOffset(MBB, MI, MI->getDebugLoc(), DCPU32::EX, Base, Disp);
    Base = DCPU32::EX;
    Disp = 0;
  }
  MI->getOperand(FIOp).ChangeToRegister(Base, false, false, Base == DCPU32::EX);
  MI->getOperand(FIOp + 1).setImm(Disp);
  return false;
}
