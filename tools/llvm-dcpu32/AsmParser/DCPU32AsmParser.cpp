#include "MCTargetDesc/DCPU32MCForms.h"
#include "llvm/ADT/STLExtras.h"
#include "llvm/MC/MCExpr.h"
#include "llvm/MC/MCInst.h"
#include "llvm/MC/MCParser/MCAsmParser.h"
#include "llvm/MC/MCParser/MCParsedAsmOperand.h"
#include "llvm/MC/MCParser/MCTargetAsmParser.h"
#include "llvm/MC/MCStreamer.h"
#include "llvm/Support/MathExtras.h"

using namespace llvm;
using namespace llvm::dcpu32;

namespace {
struct Parsed final : MCParsedAsmOperand {
  MCOperand Value;
  SMLoc Start, End;
  const Form *Mnemonic = nullptr;
  Parsed(MCOperand V, SMLoc S, SMLoc E, const Form *F = nullptr)
      : Value(V), Start(S), End(E), Mnemonic(F) {}
  bool isToken() const override { return Mnemonic; }
  bool isReg() const override { return Value.isReg(); }
  bool isImm() const override { return Value.isImm() || Value.isExpr(); }
  bool isMem() const override { return false; } // memory operands are flattened
  MCRegister getReg() const override { return Value.getReg(); }
  SMLoc getStartLoc() const override { return Start; }
  SMLoc getEndLoc() const override { return End; }
  void print(raw_ostream &OS, const MCAsmInfo &) const override {
    if (Mnemonic)
      OS << Mnemonic->Name;
    else
      Value.print(OS);
  }
};

static MCRegister registerByName(StringRef Name) {
  static constexpr StringLiteral Names[] = {
      "A",  "B",  "C",   "X",  "Y",    "Z",  "I", "J",
      "R8", "R9", "R10", "EX", "ZERO", "TP", "L", "SP"};
  static constexpr MCPhysReg Regs[] = {
      DCPU32::A,    DCPU32::B,  DCPU32::C,  DCPU32::X,  DCPU32::Y,   DCPU32::Z,
      DCPU32::I,    DCPU32::J,  DCPU32::R8, DCPU32::R9, DCPU32::R10, DCPU32::EX,
      DCPU32::ZERO, DCPU32::TP, DCPU32::L,  DCPU32::SP};
  for (unsigned I = 0; I < std::size(Names); ++I)
    if (Name.equals_insensitive(Names[I]))
      return Regs[I];
  unsigned Index;
  if (Name.consume_front_insensitive("R") && !Name.getAsInteger(10, Index) &&
      Index < std::size(Regs))
    return Regs[Index];
  return MCRegister();
}

class DCPU32AsmParser final : public MCTargetAsmParser {
  MCAsmParser &P;

  ParseStatus tryParseRegister(MCRegister &Reg, SMLoc &Start,
                               SMLoc &End) override {
    const auto &Tok = P.getTok();
    if (Tok.isNot(AsmToken::Identifier) ||
        !(Reg = registerByName(Tok.getString())))
      return ParseStatus::NoMatch;
    Start = Tok.getLoc();
    End = Tok.getEndLoc();
    P.Lex();
    return ParseStatus::Success;
  }

  bool parseRegister(MCRegister &Reg, SMLoc &Start, SMLoc &End) override {
    return !tryParseRegister(Reg, Start, End).isSuccess() &&
           Error(P.getTok().getLoc(), "expected DCPU32 register");
  }

  bool gpr(OperandVector &Ops) {
    MCRegister Reg;
    SMLoc Start, End;
    if (parseRegister(Reg, Start, End))
      return true;
    Ops.push_back(
        std::make_unique<Parsed>(MCOperand::createReg(Reg), Start, End));
    return false;
  }

  bool immediate(char Kind, OperandVector &Ops) {
    const auto &Tok = P.getTok();
    SMLoc Start = Tok.getLoc(), End;
    if (Kind == 'c' && Tok.is(AsmToken::Identifier)) {
      static constexpr StringLiteral Csr[] = {
          "STATUS", "TVEC", "EPC", "ESTATUS", "CAUSE", "BADADDR",
          "PTBR",   "ASID", "USP", "IP",      "KSP"};
      for (unsigned I = 0; I < std::size(Csr); ++I)
        if (Tok.getString().equals_insensitive(Csr[I])) {
          Ops.push_back(std::make_unique<Parsed>(MCOperand::createImm(I), Start,
                                                 Tok.getEndLoc()));
          P.Lex();
          return false;
        }
    }
    const MCExpr *Expr;
    if (P.parseExpression(Expr, End))
      return true;
    int64_t N;
    MCOperand Value;
    if (Expr->evaluateAsAbsolute(N)) {
      bool Fits = false;
      switch (Kind) {
      case 's':
      case 'b':
        Fits = isInt<18>(N);
        break;
      case 'u':
      case 'c':
        Fits = isUInt<18>(N);
        break;
      case 'j':
        Fits = isInt<26>(N);
        break;
      case 'h':
        Fits = isUInt<22>(N);
        break;
      case 'w':
        Fits = isInt<32>(N) || isUInt<32>(N);
        break;
      }
      if (!Fits)
        return Error(Start, "immediate does not fit DCPU32 instruction field");
      Value = MCOperand::createImm(N);
    } else {
      if (Kind != 'w' && Kind != 'j' && Kind != 'b')
        return Error(Start, "expected absolute immediate for this instruction");
      Value = MCOperand::createExpr(Expr);
    }
    Ops.push_back(std::make_unique<Parsed>(Value, Start, End));
    return false;
  }

  bool memory(OperandVector &Ops) {
    if (P.parseToken(AsmToken::LBrac, "expected [base+offset]") || gpr(Ops))
      return true;
    const auto &Tok = P.getTok();
    if (Tok.is(AsmToken::RBrac))
      Ops.push_back(std::make_unique<Parsed>(MCOperand::createImm(0),
                                             Tok.getLoc(), Tok.getLoc()));
    else {
      if (Tok.isNot(AsmToken::Plus) && Tok.isNot(AsmToken::Minus))
        return Error(Tok.getLoc(), "expected +, - or ] after base register");
      if (immediate('s', Ops))
        return true;
    }
    return P.parseToken(AsmToken::RBrac, "expected ] after displacement");
  }

  bool parseInstruction(ParseInstructionInfo &, StringRef Name, SMLoc Loc,
                        OperandVector &Ops) override {
    auto F = llvm::find_if(Forms, [Name](const Form &F) {
      return Name.equals_insensitive(F.Name);
    });
    if (F == std::end(Forms))
      return Error(Loc, "unknown DCPU32 instruction");
    Ops.push_back(std::make_unique<Parsed>(MCOperand(), Loc, Loc, F));
    for (char Kind : F->Operands) {
      if (Ops.size() > 1 && P.parseComma())
        return true;
      if (Kind == 'r'   ? gpr(Ops)
          : Kind == 'm' ? memory(Ops)
                        : immediate(Kind, Ops))
        return true;
    }
    return P.parseToken(AsmToken::EndOfStatement,
                        "unexpected operand after instruction");
  }

  bool matchAndEmitInstruction(SMLoc Loc, unsigned &Opcode, OperandVector &Ops,
                               MCStreamer &Out, uint64_t &,
                               bool MSAsm) override {
    if (MSAsm)
      return Error(Loc, "DCPU32 supports GNU-style inline assembly");
    MCInst Inst;
    Opcode = static_cast<Parsed &>(*Ops.front()).Mnemonic->Opcode;
    Inst.setOpcode(Opcode);
    Inst.setLoc(Loc);
    for (const auto &P : llvm::drop_begin(Ops)) {
      const auto &Value = static_cast<const Parsed &>(*P).Value;
      Inst.addOperand(Value);
      // LLVM represents CAS's expected value as a tied use of its output.
      if (Opcode == DCPU32::CAS && Inst.getNumOperands() == 1)
        Inst.addOperand(Value);
    }
    Out.emitInstruction(Inst, getSTI());
    return false;
  }

  void convertToMapAndConstraints(unsigned, const OperandVector &) override {}

public:
  DCPU32AsmParser(const MCSubtargetInfo &STI, MCAsmParser &Parser,
                  const MCInstrInfo &MII)
      : MCTargetAsmParser(STI, MII), P(Parser) {
    P.addAliasForDirective(".word", ".long");
  }
};
} // namespace

void llvm::registerDCPU32AsmParser(Target &T) {
  RegisterMCAsmParser<DCPU32AsmParser> Parser(T);
}
