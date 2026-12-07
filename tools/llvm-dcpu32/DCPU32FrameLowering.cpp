#include "DCPU32FrameLowering.h"
#include "DCPU32.h"
#include "DCPU32InstrInfo.h"
#include "llvm/ADT/BitVector.h"
#include "llvm/CodeGen/MachineFrameInfo.h"
#include "llvm/CodeGen/MachineInstrBuilder.h"
#include "llvm/Target/TargetMachine.h"
#include "llvm/MC/MCDwarf.h"
#include <iterator>

using namespace llvm;

static const DCPU32InstrInfo &instructions(const MachineFunction &MF) {
  return *static_cast<const DCPU32InstrInfo *>(
      MF.getSubtarget().getInstrInfo());
}

static bool realignsStack(const MachineFunction &MF) {
  return MF.getSubtarget().getRegisterInfo()->hasStackRealignment(MF);
}

bool DCPU32FrameLowering::hasFPImpl(const MachineFunction &MF) const {
  const auto &MFI = MF.getFrameInfo();
  return MFI.hasVarSizedObjects() || MFI.isFrameAddressTaken() ||
         realignsStack(MF) ||
         MF.getTarget().Options.DisableFramePointerElim(MF);
}

bool DCPU32FrameLowering::usesAlignedBase(const MachineFunction &MF) {
  return MF.getFrameInfo().hasVarSizedObjects() && realignsStack(MF);
}

bool DCPU32FrameLowering::hasReservedCallFrame(
    const MachineFunction &MF) const {
  return !MF.getFrameInfo().hasVarSizedObjects();
}

void DCPU32FrameLowering::determineCalleeSaves(MachineFunction &MF,
                                               BitVector &SavedRegs,
                                               RegScavenger *RS) const {
  TargetFrameLowering::determineCalleeSaves(MF, SavedRegs, RS);
  if (hasFP(MF))
    SavedRegs.set(DCPU32::R10);
  if (usesAlignedBase(MF))
    SavedRegs.set(DCPU32::R9);
  if (MF.getFrameInfo().hasCalls())
    SavedRegs.set(DCPU32::L);
}

static void cfi(MachineFunction &MF, MachineBasicBlock &MBB,
                MachineBasicBlock::iterator At, const MCCFIInstruction &Rule) {
  BuildMI(MBB, At, DebugLoc(), instructions(MF).get(TargetOpcode::CFI_INSTRUCTION))
      .addCFIIndex(MF.addFrameInst(Rule));
}

void DCPU32FrameLowering::emitPrologue(MachineFunction &MF,
                                       MachineBasicBlock &MBB) const {
  const auto &MFI = MF.getFrameInfo();
  const auto &TII = instructions(MF);
  auto Save = MBB.begin();
  // PEI emits exactly one STW per callee-save slot before the function body.
  auto Body = std::next(Save, MFI.getCalleeSavedInfo().size());
  if (int64_t Size = MFI.getStackSize())
    TII.addOffset(MBB, Save, DebugLoc(), DCPU32::SP, DCPU32::SP, -Size,
                  MachineInstr::FrameSetup);

  if (MF.needsFrameMoves()) {
    cfi(MF, MBB, Save, MCCFIInstruction::cfiDefCfaOffset(nullptr, MFI.getStackSize()));
    for (auto Store = Save; Store != Body;) {
      const auto &MI = *Store++;
      const unsigned Reg = MF.getSubtarget().getRegisterInfo()->getDwarfRegNum(MI.getOperand(0).getReg(), false);
      const int FI = MI.getOperand(1).getIndex();
      cfi(MF, MBB, Store, MCCFIInstruction::createOffset(nullptr, Reg, MFI.getObjectOffset(FI)));
    }
  }
  if (hasFP(MF)) {
    BuildMI(MBB, Body, DebugLoc(), TII.get(DCPU32::MOV), DCPU32::R10)
        .addReg(DCPU32::SP)
        .setMIFlag(MachineInstr::FrameSetup);
    if (MF.needsFrameMoves())
      cfi(MF, MBB, Body, MCCFIInstruction::createDefCfaRegister(nullptr, 10));
  }
  // R10 records the post-allocation SP before alignment, keeping incoming
  // arguments and saved registers reachable at their fixed ABI offsets.
  if (realignsStack(MF)) {
    int64_t Mask = -int64_t(MFI.getMaxAlign().value());
    BuildMI(MBB, Body, DebugLoc(), TII.get(DCPU32::LI), DCPU32::EX)
        .addImm(Mask)
        .setMIFlag(MachineInstr::FrameSetup);
    BuildMI(MBB, Body, DebugLoc(), TII.get(DCPU32::AND), DCPU32::SP)
        .addReg(DCPU32::SP)
        .addReg(DCPU32::EX, RegState::Kill)
        .setMIFlag(MachineInstr::FrameSetup);
    // Dynamic allocations can subsequently move SP; retain the aligned base.
    if (usesAlignedBase(MF))
      BuildMI(MBB, Body, DebugLoc(), TII.get(DCPU32::MOV), DCPU32::R9)
          .addReg(DCPU32::SP)
          .setMIFlag(MachineInstr::FrameSetup);
  }
}

void DCPU32FrameLowering::emitEpilogue(MachineFunction &MF,
                                       MachineBasicBlock &MBB) const {
  const auto &MFI = MF.getFrameInfo();
  const auto &TII = instructions(MF);
  auto Ret = MBB.getFirstTerminator();
  // Reloads immediately precede the terminator. Keep the body rule intact
  // for later blocks in machine layout, even with multiple return sites.
  auto Restore = std::prev(Ret, MFI.getCalleeSavedInfo().size());
  const bool CFI = MF.needsFrameMoves();
  if (CFI)
    cfi(MF, MBB, Restore, MCCFIInstruction::createRememberState(nullptr));
  if (hasFP(MF)) {
    BuildMI(MBB, Restore, DebugLoc(), TII.get(DCPU32::MOV), DCPU32::SP)
        .addReg(DCPU32::R10)
        .setMIFlag(MachineInstr::FrameDestroy);
    if (CFI)
      cfi(MF, MBB, Restore, MCCFIInstruction::createDefCfaRegister(nullptr, 15));
  }
  if (CFI) {
    for (auto Load = Restore; Load != Ret;) {
      const auto &MI = *Load++;
      const unsigned Reg = MF.getSubtarget().getRegisterInfo()->getDwarfRegNum(MI.getOperand(0).getReg(), false);
      cfi(MF, MBB, Load, MCCFIInstruction::createSameValue(nullptr, Reg));
    }
  }
  if (int64_t Size = MFI.getStackSize())
    TII.addOffset(MBB, Ret, DebugLoc(), DCPU32::SP, DCPU32::SP, Size,
                  MachineInstr::FrameDestroy);
  if (CFI) {
    cfi(MF, MBB, Ret, MCCFIInstruction::cfiDefCfaOffset(nullptr, 0));
    // The streamer closes this CFI state after the last terminator byte.
    // Machine IR forbids inserting a non-terminator after RET.
    Ret->setFlag(MachineInstr::FrameDestroy);
  }
}

StackOffset
DCPU32FrameLowering::getFrameIndexReference(const MachineFunction &MF, int FI,
                                            Register &Base) const {
  const auto &MFI = MF.getFrameInfo();
  Base = hasFP(MF) ? DCPU32::R10 : DCPU32::SP;
  // Callee-saves are accessed before the frame pointer has been established
  // and after the unaligned stack pointer has been recovered.
  if (llvm::any_of(MFI.getCalleeSavedInfo(), [FI](const CalleeSavedInfo &CSI) {
        return CSI.getFrameIdx() == FI;
      }))
    Base = DCPU32::SP;
  else if (!MFI.isFixedObjectIndex(FI) && realignsStack(MF))
    Base = usesAlignedBase(MF) ? DCPU32::R9 : DCPU32::SP;

  return StackOffset::getFixed(MFI.getObjectOffset(FI) +
                               int64_t(MFI.getStackSize()) +
                               MFI.getOffsetAdjustment());
}

MachineBasicBlock::iterator DCPU32FrameLowering::eliminateCallFramePseudoInstr(
    MachineFunction &MF, MachineBasicBlock &MBB,
    MachineBasicBlock::iterator MI) const {
  if (!hasReservedCallFrame(MF)) {
    int64_t Bytes = alignTo(MI->getOperand(0).getImm(), getStackAlign());
    if (Bytes) {
      if (MI->getOpcode() == DCPU32::ADJCALLSTACKDOWN)
        Bytes = -Bytes;
      instructions(MF).addOffset(MBB, MI, MI->getDebugLoc(), DCPU32::SP,
                                 DCPU32::SP, Bytes);
    }
  }
  return MBB.erase(MI);
}
