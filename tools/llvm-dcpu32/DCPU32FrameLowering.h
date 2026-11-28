#pragma once

#include "llvm/CodeGen/TargetFrameLowering.h"

namespace llvm {

class DCPU32FrameLowering final : public TargetFrameLowering {
public:
  DCPU32FrameLowering()
      : TargetFrameLowering(StackGrowsDown, Align(16), 0, Align(16)) {}

  void emitPrologue(MachineFunction &MF, MachineBasicBlock &MBB) const override;
  void emitEpilogue(MachineFunction &MF, MachineBasicBlock &MBB) const override;
  void determineCalleeSaves(MachineFunction &MF, BitVector &SavedRegs,
                            RegScavenger *RS = nullptr) const override;
  bool hasReservedCallFrame(const MachineFunction &MF) const override;
  MachineBasicBlock::iterator
  eliminateCallFramePseudoInstr(MachineFunction &MF, MachineBasicBlock &MBB,
                                MachineBasicBlock::iterator MI) const override;
  StackOffset getFrameIndexReference(const MachineFunction &MF, int FI,
                                     Register &Base) const override;
  static bool usesAlignedBase(const MachineFunction &MF);

protected:
  bool hasFPImpl(const MachineFunction &MF) const override;
};
} // namespace llvm
