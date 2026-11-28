#pragma once
#include "DCPU32.h"
#include <array>

namespace llvm::dcpu32 {
// The first 51 entries have the exact hardware order specified by ISA v1.
// Aliases follow HALT and are expanded by the code emitter.
// Operand letters: r = GPR, m = [base+displacement], c = CSR,
// s/u = signed/unsigned 18-bit, h = unsigned 22-bit upper immediate,
// b/j = relative 18/26-bit target, w = full word constant or symbol.
struct Form {
  StringLiteral Name;
  unsigned Opcode;
  StringLiteral Operands;
};

#define OP(Name, Operands) {#Name, DCPU32::Name, Operands}
inline constexpr Form Forms[] = {
    OP(NOP, ""),
    OP(ADD, "rrr"),
    OP(SUB, "rrr"),
    OP(MUL, "rrr"),
    OP(MULHU, "rrr"),
    OP(MULHS, "rrr"),
    OP(DIVU, "rrr"),
    OP(DIVS, "rrr"),
    OP(REMU, "rrr"),
    OP(REMS, "rrr"),
    OP(AND, "rrr"),
    OP(BOR, "rrr"),
    OP(XOR, "rrr"),
    OP(SHL, "rrr"),
    OP(SHR, "rrr"),
    OP(ASR, "rrr"),
    OP(SLTU, "rrr"),
    OP(SLTS, "rrr"),
    OP(ADDI, "rrs"),
    OP(ANDI, "rru"),
    OP(ORI, "rru"),
    OP(XORI, "rru"),
    OP(LUI, "rh"),
    OP(AUIPC, "rh"),
    OP(LDBU, "rm"),
    OP(LDBS, "rm"),
    OP(LDHU, "rm"),
    OP(LDHS, "rm"),
    OP(LDW, "rm"),
    OP(STB, "rm"),
    OP(STH, "rm"),
    OP(STW, "rm"),
    OP(BEQ, "rrb"),
    OP(BNE, "rrb"),
    OP(BLTU, "rrb"),
    OP(BGEU, "rrb"),
    OP(BLTS, "rrb"),
    OP(BGES, "rrb"),
    OP(JMP, "j"),
    OP(CALL, "j"),
    OP(JALR, "rrs"),
    OP(CAS, "rrr"),
    OP(FENCE, ""),
    OP(FENCEI, ""),
    OP(SYS, ""),
    OP(CSRR, "rc"),
    OP(CSRW, "cr"),
    OP(ERET, ""),
    OP(TLBI, ""),
    OP(WFI, ""),
    OP(HALT, ""),
    OP(RET, ""),
    OP(LI, "rw"),
    {"SET", DCPU32::MOV, "rr"},
    {"LA", DCPU32::LI, "rw"},
    {"JSR", DCPU32::CALL, "j"},
};
#undef OP

inline constexpr auto MachineOpcodes = [] {
  std::array<unsigned, DCPU32::INSTRUCTION_LIST_END> Codes{};
  for (unsigned I = 0; I <= 50; ++I)
    Codes[Forms[I].Opcode] = I;
  return Codes;
}();
static_assert(Forms[50].Opcode == DCPU32::HALT);
} // namespace llvm::dcpu32
