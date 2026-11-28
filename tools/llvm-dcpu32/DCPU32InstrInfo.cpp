#include "DCPU32InstrInfo.h"
#include "DCPU32.h"
#include "llvm/CodeGen/MachineFrameInfo.h"
#include "llvm/CodeGen/MachineInstrBuilder.h"
#include "llvm/CodeGen/TargetSubtargetInfo.h"
#include "llvm/Support/MathExtras.h"

using namespace llvm;

#define GET_INSTRINFO_CTOR_DTOR
#include "DCPU32GenInstrInfo.inc"

DCPU32InstrInfo::DCPU32InstrInfo(const TargetSubtargetInfo &STI)
    : DCPU32GenInstrInfo(STI, RI, DCPU32::ADJCALLSTACKDOWN,
                         DCPU32::ADJCALLSTACKUP) {}

void DCPU32InstrInfo::copyPhysReg(MachineBasicBlock &MBB,
                                  MachineBasicBlock::iterator MI,
                                  const DebugLoc &DL, Register Dest,
                                  Register Src, bool KillSrc,
                                  bool RenamableDest, bool RenamableSrc) const {
  BuildMI(MBB, MI, DL, get(DCPU32::MOV))
      .addReg(Dest, RegState::Define | getRenamableRegState(RenamableDest))
      .addReg(Src,
              getKillRegState(KillSrc) | getRenamableRegState(RenamableSrc));
}

static MachineMemOperand *stackWord(MachineBasicBlock &MBB, int FI,
                                    MachineMemOperand::Flags Flags) {
  MachineFunction &MF = *MBB.getParent();
  return MF.getMachineMemOperand(MachinePointerInfo::getFixedStack(MF, FI),
                                 Flags, 4,
                                 MF.getFrameInfo().getObjectAlign(FI));
}

void DCPU32InstrInfo::storeRegToStackSlot(MachineBasicBlock &MBB,
                                          MachineBasicBlock::iterator MI,
                                          Register Src, bool IsKill, int FI,
                                          const TargetRegisterClass *RC,
                                          Register VReg,
                                          MachineInstr::MIFlag Flags) const {
  BuildMI(MBB, MI, DebugLoc(), get(DCPU32::STW))
      .addReg(Src, getKillRegState(IsKill))
      .addFrameIndex(FI)
      .addImm(0)
      .addMemOperand(stackWord(MBB, FI, MachineMemOperand::MOStore))
      .setMIFlag(Flags);
}

void DCPU32InstrInfo::loadRegFromStackSlot(MachineBasicBlock &MBB,
                                           MachineBasicBlock::iterator MI,
                                           Register Dest, int FI,
                                           const TargetRegisterClass *RC,
                                           Register VReg, unsigned SubReg,
                                           MachineInstr::MIFlag Flags) const {
  assert(SubReg == 0 && "DCPU32 has no subregisters");
  BuildMI(MBB, MI, DebugLoc(), get(DCPU32::LDW), Dest)
      .addFrameIndex(FI)
      .addImm(0)
      .addMemOperand(stackWord(MBB, FI, MachineMemOperand::MOLoad))
      .setMIFlag(Flags);
}

static Register stackSlot(const MachineInstr &MI, unsigned Opcode, int &FI) {
  if (MI.getOpcode() != Opcode || !MI.getOperand(1).isFI() ||
      !MI.getOperand(2).isImm() || MI.getOperand(2).getImm() != 0)
    return Register();
  FI = MI.getOperand(1).getIndex();
  return MI.getOperand(0).getReg();
}

Register DCPU32InstrInfo::isLoadFromStackSlot(const MachineInstr &MI,
                                              int &FI) const {
  return stackSlot(MI, DCPU32::LDW, FI);
}

Register DCPU32InstrInfo::isStoreToStackSlot(const MachineInstr &MI,
                                             int &FI) const {
  return stackSlot(MI, DCPU32::STW, FI);
}

static unsigned oppositeBranch(unsigned Opcode) {
  switch (Opcode) {
  case DCPU32::BEQ:
    return DCPU32::BNE;
  case DCPU32::BNE:
    return DCPU32::BEQ;
  case DCPU32::BLTU:
    return DCPU32::BGEU;
  case DCPU32::BGEU:
    return DCPU32::BLTU;
  case DCPU32::BLTS:
    return DCPU32::BGES;
  case DCPU32::BGES:
    return DCPU32::BLTS;
  default:
    return 0;
  }
}

bool DCPU32InstrInfo::analyzeBranch(MachineBasicBlock &MBB,
                                    MachineBasicBlock *&True,
                                    MachineBasicBlock *&False,
                                    SmallVectorImpl<MachineOperand> &Cond,
                                    bool AllowModify) const {
  True = False = nullptr;
  Cond.clear();
  for (MachineInstr &MI : MBB.terminators()) {
    if (MI.isDebugInstr())
      continue;
    unsigned Opcode = MI.getOpcode();
    if (Opcode == DCPU32::JMP) {
      if (!True)
        True = MI.getOperand(0).getMBB();
      else if (!Cond.empty() && !False)
        False = MI.getOperand(0).getMBB();
      else
        return true;
    } else if (!True && oppositeBranch(Opcode)) {
      Cond.push_back(MachineOperand::CreateImm(Opcode));
      Cond.push_back(MI.getOperand(0));
      Cond.push_back(MI.getOperand(1));
      True = MI.getOperand(2).getMBB();
    } else {
      return true;
    }
  }
  return false;
}

unsigned DCPU32InstrInfo::removeBranch(MachineBasicBlock &MBB,
                                       int *BytesRemoved) const {
  unsigned Count = 0;
  while (true) {
    auto MI = MBB.getLastNonDebugInstr();
    if (MI == MBB.end() ||
        (MI->getOpcode() != DCPU32::JMP && !oppositeBranch(MI->getOpcode())))
      break;
    MI->eraseFromParent();
    ++Count;
  }
  if (BytesRemoved)
    *BytesRemoved = 4 * Count;
  return Count;
}

unsigned DCPU32InstrInfo::insertBranch(
    MachineBasicBlock &MBB, MachineBasicBlock *True, MachineBasicBlock *False,
    ArrayRef<MachineOperand> Cond, const DebugLoc &DL, int *BytesAdded) const {
  assert(True && (Cond.empty() || Cond.size() == 3));
  if (Cond.empty()) {
    assert(!False);
    BuildMI(&MBB, DL, get(DCPU32::JMP)).addMBB(True);
  } else {
    BuildMI(&MBB, DL, get(Cond[0].getImm()))
        .add(Cond[1])
        .add(Cond[2])
        .addMBB(True);
    if (False)
      BuildMI(&MBB, DL, get(DCPU32::JMP)).addMBB(False);
  }
  unsigned Count = False ? 2 : 1;
  if (BytesAdded)
    *BytesAdded = Count * 4;
  return Count;
}

bool DCPU32InstrInfo::reverseBranchCondition(
    SmallVectorImpl<MachineOperand> &Cond) const {
  if (Cond.size() != 3)
    return true;
  auto Opcode = oppositeBranch(Cond[0].getImm());
  if (!Opcode)
    return true;
  Cond[0].setImm(Opcode);
  return false;
}

void DCPU32InstrInfo::addOffset(MachineBasicBlock &MBB,
                                MachineBasicBlock::iterator MI,
                                const DebugLoc &DL, Register Dest,
                                Register Base, int64_t Offset,
                                MachineInstr::MIFlag Flags) const {
  if (isInt<18>(Offset)) {
    BuildMI(MBB, MI, DL, get(DCPU32::ADDI), Dest)
        .addReg(Base)
        .addImm(Offset)
        .setMIFlag(Flags);
    return;
  }
  BuildMI(MBB, MI, DL, get(DCPU32::LI), DCPU32::EX)
      .addImm(static_cast<int32_t>(Offset))
      .setMIFlag(Flags);
  BuildMI(MBB, MI, DL, get(DCPU32::ADD), Dest)
      .addReg(Base)
      .addReg(DCPU32::EX, RegState::Kill)
      .setMIFlag(Flags);
}
