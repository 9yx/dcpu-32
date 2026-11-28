#pragma once

#include "DCPU32RegisterInfo.h"
#include "llvm/CodeGen/TargetInstrInfo.h"

#define GET_INSTRINFO_HEADER
#include "DCPU32GenInstrInfo.inc"

namespace llvm {

class DCPU32InstrInfo final : public DCPU32GenInstrInfo {
  const DCPU32RegisterInfo RI;

public:
  explicit DCPU32InstrInfo(const TargetSubtargetInfo &STI);
  const DCPU32RegisterInfo &getRegisterInfo() const { return RI; }

  void copyPhysReg(MachineBasicBlock &MBB, MachineBasicBlock::iterator MI,
                   const DebugLoc &DL, Register Dest, Register Src,
                   bool KillSrc, bool RenamableDest,
                   bool RenamableSrc) const override;
  void storeRegToStackSlot(
      MachineBasicBlock &MBB, MachineBasicBlock::iterator MI, Register Src,
      bool IsKill, int FI, const TargetRegisterClass *RC, Register VReg,
      MachineInstr::MIFlag Flags = MachineInstr::NoFlags) const override;
  void loadRegFromStackSlot(
      MachineBasicBlock &MBB, MachineBasicBlock::iterator MI, Register Dest,
      int FI, const TargetRegisterClass *RC, Register VReg, unsigned SubReg = 0,
      MachineInstr::MIFlag Flags = MachineInstr::NoFlags) const override;
  Register isLoadFromStackSlot(const MachineInstr &MI, int &FI) const override;
  Register isStoreToStackSlot(const MachineInstr &MI, int &FI) const override;
  bool analyzeBranch(MachineBasicBlock &MBB, MachineBasicBlock *&True,
                     MachineBasicBlock *&False,
                     SmallVectorImpl<MachineOperand> &Cond,
                     bool AllowModify = false) const override;
  unsigned removeBranch(MachineBasicBlock &MBB,
                        int *BytesRemoved = nullptr) const override;
  unsigned insertBranch(MachineBasicBlock &MBB, MachineBasicBlock *True,
                        MachineBasicBlock *False, ArrayRef<MachineOperand> Cond,
                        const DebugLoc &DL,
                        int *BytesAdded = nullptr) const override;
  bool
  reverseBranchCondition(SmallVectorImpl<MachineOperand> &Cond) const override;

  // EX is reserved throughout allocation so even PEI can materialize a full
  // 32-bit displacement without clobbering any virtual value or incoming arg.
  void addOffset(MachineBasicBlock &MBB, MachineBasicBlock::iterator MI,
                 const DebugLoc &DL, Register Dest, Register Base,
                 int64_t Offset,
                 MachineInstr::MIFlag Flags = MachineInstr::NoFlags) const;
};
} // namespace llvm
