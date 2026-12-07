#include "DCPU32.h"
#include "llvm/CodeGen/AsmPrinter.h"
#include "llvm/CodeGen/MachineInstr.h"
#include "llvm/MC/MCExpr.h"
#include "llvm/MC/MCInst.h"
#include "llvm/MC/MCRegisterInfo.h"
#include "llvm/MC/MCStreamer.h"
#include "llvm/Target/TargetMachine.h"

using namespace llvm;
namespace {
class Printer final : public AsmPrinter {
public:
  Printer(TargetMachine &TM, std::unique_ptr<MCStreamer> S)
      : AsmPrinter(TM, std::move(S)) {}
  StringRef getPassName() const override { return "DCPU32 assembly printer"; }
  bool PrintAsmOperand(const MachineInstr *MI, unsigned I, const char *Modifier,
                       raw_ostream &OS) override {
    if (Modifier && *Modifier)
      return AsmPrinter::PrintAsmOperand(MI, I, Modifier, OS);
    const MachineOperand &Op = MI->getOperand(I);
    if (Op.isReg())
      OS << TM.getMCRegisterInfo().getName(Op.getReg());
    else if (Op.isImm())
      OS << Op.getImm();
    else
      return AsmPrinter::PrintAsmOperand(MI, I, Modifier, OS);
    return false;
  }
  void emitBasicBlockEnd(const MachineBasicBlock &MBB) override {
    if (MF->needsFrameMoves() && OutStreamer->hasUnfinishedDwarfFrameInfo()) {
      auto Ret = MBB.getFirstTerminator();
      if (Ret != MBB.end() && Ret->getFlag(MachineInstr::FrameDestroy))
        OutStreamer->emitCFIRestoreState(SMLoc());
    }
    AsmPrinter::emitBasicBlockEnd(MBB);
  }
  void emitInstruction(const MachineInstr *MI) override {
    MCInst Inst;
    Inst.setOpcode(MI->getOpcode());
    for (const MachineOperand &Op : MI->explicit_operands()) {
      if (Op.isRegMask() || (Op.isReg() && Op.isImplicit()))
        continue;
      if (Op.isReg()) {
        Inst.addOperand(MCOperand::createReg(Op.getReg()));
      } else if (Op.isImm()) {
        Inst.addOperand(MCOperand::createImm(Op.getImm()));
      } else {
        MCSymbol *Sym;
        int64_t Offset = 0;
        if (Op.isMBB())
          Sym = Op.getMBB()->getSymbol();
        else if (Op.isGlobal()) {
          Sym = getSymbol(Op.getGlobal());
          Offset = Op.getOffset();
        } else if (Op.isSymbol()) {
          Sym = GetExternalSymbolSymbol(Op.getSymbolName());
          Offset = Op.getOffset();
        } else if (Op.isCPI()) {
          Sym = GetCPISymbol(Op.getIndex());
          Offset = Op.getOffset();
        } else if (Op.isJTI())
          Sym = GetJTISymbol(Op.getIndex());
        else if (Op.isBlockAddress()) {
          Sym = GetBlockAddressSymbol(Op.getBlockAddress());
          Offset = Op.getOffset();
        } else
          report_fatal_error("unsupported DCPU32 machine operand");
        const MCExpr *Expr = MCSymbolRefExpr::create(Sym, OutContext);
        if (Offset)
          Expr = MCBinaryExpr::createAdd(
              Expr, MCConstantExpr::create(Offset, OutContext), OutContext);
        Inst.addOperand(MCOperand::createExpr(Expr));
      }
    }
    OutStreamer->emitInstruction(Inst, getSubtargetInfo());
  }
};
} // namespace
void llvm::registerDCPU32AsmPrinter(Target &T) {
  RegisterAsmPrinter<Printer> P(T);
}
