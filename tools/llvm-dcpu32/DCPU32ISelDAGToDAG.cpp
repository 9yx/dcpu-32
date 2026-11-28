#include "DCPU32ISelLowering.h"
#include "DCPU32TargetMachine.h"
#include "llvm/CodeGen/SelectionDAGISel.h"
#include "llvm/Pass.h"
#include "llvm/Support/MathExtras.h"

using namespace llvm;

#define DEBUG_TYPE "dcpu32-isel"

namespace llvm {
void initializeDCPU32DAGSelectorLegacyPass(PassRegistry &);
}

namespace {
// Normalize the ten integer predicates into EQ, NE, LT and GE. Exchanging
// operands handles GT and LE without arithmetic that could overflow.
struct Comparison {
  unsigned Branch;
  bool Swap;
};

Comparison comparison(ISD::CondCode CC) {
  switch (CC) {
  case ISD::SETEQ:
    return {DCPU32::BEQ, false};
  case ISD::SETNE:
    return {DCPU32::BNE, false};
  case ISD::SETLT:
    return {DCPU32::BLTS, false};
  case ISD::SETGT:
    return {DCPU32::BLTS, true};
  case ISD::SETGE:
    return {DCPU32::BGES, false};
  case ISD::SETLE:
    return {DCPU32::BGES, true};
  case ISD::SETULT:
    return {DCPU32::BLTU, false};
  case ISD::SETUGT:
    return {DCPU32::BLTU, true};
  case ISD::SETUGE:
    return {DCPU32::BGEU, false};
  case ISD::SETULE:
    return {DCPU32::BGEU, true};
  default:
    llvm_unreachable("unexpected legalized DCPU32 integer predicate");
  }
}

class DCPU32DAGSelector final : public SelectionDAGISel {
public:
  explicit DCPU32DAGSelector(DCPU32TargetMachine &TM) : SelectionDAGISel(TM) {}

private:
#include "DCPU32GenDAGISel.inc"

  SDValue imm(int64_t Value, const SDLoc &DL) {
    return CurDAG->getTargetConstant(Value, DL, MVT::i32);
  }

  SDValue zero() { return CurDAG->getRegister(DCPU32::ZERO, MVT::i32); }

  bool selectAddr(SDValue Addr, SDValue &Base, SDValue &Offset) {
    SDLoc DL(Addr);
    int64_t Disp = 0;
    Base = Addr;
    if (Addr.getOpcode() == ISD::ADD) {
      if (const auto *C = dyn_cast<ConstantSDNode>(Addr.getOperand(1))) {
        if (isInt<18>(C->getSExtValue())) {
          Disp = C->getSExtValue();
          Base = Addr.getOperand(0);
        }
      }
    }
    if (const auto *FI = dyn_cast<FrameIndexSDNode>(Base))
      Base = CurDAG->getTargetFrameIndex(FI->getIndex(), MVT::i32);
    Offset = imm(Disp, DL);
    return true;
  }

  void selectCompare(SDNode *Node, bool Branch) {
    const unsigned First = Branch ? 2 : 0;
    auto C = comparison(
        cast<CondCodeSDNode>(Node->getOperand(Branch ? 1 : 2))->get());
    SDValue LHS = Node->getOperand(First + unsigned(C.Swap));
    SDValue RHS = Node->getOperand(First + unsigned(!C.Swap));
    if (Branch) {
      SDValue Ops[] = {LHS, RHS, Node->getOperand(4), Node->getOperand(0)};
      CurDAG->SelectNodeTo(Node, C.Branch, MVT::Other, Ops);
      return;
    }
    SDLoc DL(Node);
    unsigned CompareOp = DCPU32::SLTU;
    bool Invert = false;
    switch (C.Branch) {
    case DCPU32::BEQ:
    case DCPU32::BNE:
      RHS = SDValue(CurDAG->getMachineNode(DCPU32::XOR, DL, MVT::i32, LHS, RHS),
                    0);
      LHS = zero();
      Invert = C.Branch == DCPU32::BEQ;
      break;
    case DCPU32::BGES:
    case DCPU32::BLTS:
      CompareOp = DCPU32::SLTS;
      Invert = C.Branch == DCPU32::BGES;
      break;
    case DCPU32::BGEU:
      Invert = true;
      break;
    }
    if (!Invert) {
      CurDAG->SelectNodeTo(Node, CompareOp, MVT::i32, LHS, RHS);
      return;
    }
    SDValue Flag(CurDAG->getMachineNode(CompareOp, DL, MVT::i32, LHS, RHS), 0);
    CurDAG->SelectNodeTo(Node, DCPU32::XORI, MVT::i32, Flag, imm(1, DL));
  }

  void selectCallOrReturn(SDNode *Node) {
    const bool IsCall = Node->getOpcode() == DCPU32ISD::CALL;
    unsigned Opc = DCPU32::RET;
    if (IsCall) {
      const auto Callee = Node->getOperand(1).getOpcode();
      Opc = Callee == ISD::TargetGlobalAddress ||
                    Callee == ISD::TargetExternalSymbol
                ? DCPU32::CALL
                : DCPU32::CALLR;
    }
    // MachineSDNodes store chain and glue last. Keep all live register and
    // register-mask operands from lowering so allocation sees the call ABI.
    SmallVector<SDValue, 12> Ops;
    const bool HasGlue =
        Node->getOperand(Node->getNumOperands() - 1).getValueType() ==
        MVT::Glue;
    for (unsigned I = 1, End = Node->getNumOperands() - unsigned(HasGlue);
         I < End; ++I)
      Ops.push_back(Node->getOperand(I));
    Ops.push_back(Node->getOperand(0));
    if (HasGlue)
      Ops.push_back(Node->getOperand(Node->getNumOperands() - 1));
    CurDAG->SelectNodeTo(Node, Opc, Node->getVTList(), Ops);
  }

  void Select(SDNode *Node) override {
    if (Node->isMachineOpcode()) {
      Node->setNodeId(-1);
      return;
    }
    const SDLoc DL(Node);
    switch (Node->getOpcode()) {
    case ISD::Constant: {
      const auto *C = cast<ConstantSDNode>(Node);
      if (C->isZero()) {
        SDValue Value = CurDAG->getCopyFromReg(CurDAG->getEntryNode(), DL,
                                               DCPU32::ZERO, MVT::i32);
        ReplaceNode(Node, Value.getNode());
      } else if (isInt<18>(C->getSExtValue())) {
        CurDAG->SelectNodeTo(Node, DCPU32::ADDI, MVT::i32, zero(),
                             imm(C->getSExtValue(), DL));
      } else if (isUInt<18>(C->getZExtValue())) {
        CurDAG->SelectNodeTo(Node, DCPU32::ORI, MVT::i32, zero(),
                             imm(C->getZExtValue(), DL));
      } else if ((C->getZExtValue() & 1023) == 0) {
        CurDAG->SelectNodeTo(Node, DCPU32::LUI, MVT::i32,
                             imm(C->getZExtValue() >> 10, DL));
      } else {
        CurDAG->SelectNodeTo(Node, DCPU32::LI, MVT::i32,
                             imm(C->getSExtValue(), DL));
      }
      return;
    }
    case ISD::FrameIndex: {
      const auto FI = cast<FrameIndexSDNode>(Node)->getIndex();
      CurDAG->SelectNodeTo(Node, DCPU32::ADDI, MVT::i32,
                           CurDAG->getTargetFrameIndex(FI, MVT::i32),
                           imm(0, DL));
      return;
    }
    case DCPU32ISD::WRAPPER:
      CurDAG->SelectNodeTo(Node, DCPU32::LI, MVT::i32, Node->getOperand(0));
      return;
    case ISD::ATOMIC_FENCE:
      CurDAG->SelectNodeTo(Node, DCPU32::FENCE, MVT::Other,
                           Node->getOperand(0));
      return;
    case ISD::BR_CC:
    case ISD::SETCC:
      selectCompare(Node, Node->getOpcode() == ISD::BR_CC);
      return;
    case ISD::BRCOND: {
      SDValue Ops[] = {Node->getOperand(1), zero(), Node->getOperand(2),
                       Node->getOperand(0)};
      CurDAG->SelectNodeTo(Node, DCPU32::BNE, MVT::Other, Ops);
      return;
    }
    case DCPU32ISD::CALL:
    case DCPU32ISD::RET_GLUE:
      selectCallOrReturn(Node);
      return;
    default:
      SelectCode(Node);
    }
  }
};

class DCPU32DAGSelectorLegacy final : public SelectionDAGISelLegacy {
public:
  static char ID;
  explicit DCPU32DAGSelectorLegacy(DCPU32TargetMachine &TM)
      : SelectionDAGISelLegacy(ID, std::make_unique<DCPU32DAGSelector>(TM)) {}
};
} // namespace

char DCPU32DAGSelectorLegacy::ID = 0;
INITIALIZE_PASS(DCPU32DAGSelectorLegacy, DEBUG_TYPE,
                "DCPU32 SelectionDAG instruction selection", false, false)

namespace llvm {
FunctionPass *createDCPU32ISelDag(DCPU32TargetMachine &TM, CodeGenOptLevel) {
  initializeDCPU32DAGSelectorLegacyPass(*PassRegistry::getPassRegistry());
  return new DCPU32DAGSelectorLegacy(TM);
}
} // namespace llvm
