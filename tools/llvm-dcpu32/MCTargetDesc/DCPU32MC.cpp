#include "llvm/BinaryFormat/Dwarf.h"
#include "llvm/MC/MCDwarf.h"
#include "DCPU32MCForms.h"
#include "llvm/BinaryFormat/ELF.h"
#include "llvm/MC/MCAsmBackend.h"
#include "llvm/MC/MCAsmInfoELF.h"
#include "llvm/MC/MCAssembler.h"
#include "llvm/MC/MCCodeEmitter.h"
#include "llvm/MC/MCContext.h"
#include "llvm/MC/MCELFObjectWriter.h"
#include "llvm/MC/MCExpr.h"
#include "llvm/MC/MCInstPrinter.h"
#include "llvm/MC/MCInstrInfo.h"
#include "llvm/MC/MCRegisterInfo.h"
#include "llvm/MC/MCSubtargetInfo.h"
#include "llvm/Support/Endian.h"
#include "llvm/Support/MathExtras.h"
#include "llvm/Support/raw_ostream.h"

using namespace llvm;
#define GET_REGINFO_MC_DESC
#include "DCPU32GenRegisterInfo.inc"
#define GET_INSTRINFO_MC_DESC
#include "DCPU32GenInstrInfo.inc"
#define GET_SUBTARGETINFO_MC_DESC
#include "DCPU32GenSubtargetInfo.inc"

namespace {
enum Fixup : MCFixupKind { PC26 = FirstTargetFixupKind, PC18, HI22, LO10 };
class ELFWriter final : public MCELFObjectTargetWriter {
public:
  ELFWriter()
      : MCELFObjectTargetWriter(false, ELF::ELFOSABI_NONE, ELF::EM_NONE, true) {
  }
  unsigned getRelocType(const MCFixup &F, const MCValue &,
                        bool PCRelative) const override {
    if (F.getKind() == FK_Data_4 && !PCRelative)
      return 1;
    if (F.getKind() >= PC26 && F.getKind() <= LO10)
      return 2 + F.getKind() - PC26;
    report_fatal_error("unsupported DCPU32 ELF relocation");
  }
  bool needsRelocateWithSymbol(const MCValue &, unsigned) const override {
    return true;
  }
};
class Backend final : public MCAsmBackend {
public:
  Backend() : MCAsmBackend(endianness::little) {}
  std::unique_ptr<MCObjectTargetWriter>
  createObjectTargetWriter() const override {
    return std::make_unique<ELFWriter>();
  }
  bool finishLayout() const override {
    static_cast<ELFObjectWriter &>(Asm->getWriter())
        .setELFHeaderEFlags(0x44430101);
    return false;
  }
  MCFixupKindInfo getFixupKindInfo(MCFixupKind Kind) const override {
    static constexpr MCFixupKindInfo Fields[] = {{"dcpu32_pc26", 0, 26, 0},
                                                 {"dcpu32_pc18", 0, 18, 0},
                                                 {"dcpu32_hi22", 0, 22, 0},
                                                 {"dcpu32_lo10", 0, 10, 0}};
    if (Kind >= PC26 && Kind <= LO10)
      return Fields[Kind - PC26];
    return MCAsmBackend::getFixupKindInfo(Kind);
  }
  void applyFixup(const MCFragment &Frag, const MCFixup &F, const MCValue &T,
                  uint8_t *Data, uint64_t Value, bool Resolved) override {
    maybeAddReloc(Frag, F, T, Value, Resolved);
    if (!Resolved)
      return;
    auto Kind = F.getKind();
    if (Kind >= PC26 && Kind <= LO10) {
      unsigned Bits = getFixupKindInfo(Kind).TargetSize;
      if (Kind == PC26 || Kind == PC18) {
        int64_t Delta = SignExtend64<32>(Value - 4);
        if (Delta % 4 || !isIntN(Bits, Delta / 4)) {
          getContext().reportError(
              F.getLoc(),
              "DCPU32 branch displacement out of range or unaligned");
          return;
        }
        Value = Delta / 4;
      } else if (Kind == HI22)
        Value >>= 10;
      uint32_t Mask = (uint32_t(1) << Bits) - 1;
      support::endian::write32le(
          Data, (support::endian::read32le(Data) & ~Mask) | (Value & Mask));
      return;
    }
    unsigned Bytes = getFixupKindInfo(Kind).TargetSize / 8;
    for (unsigned I = 0; I < Bytes; ++I)
      Data[I] = Value >> (8 * I);
  }
  bool writeNopData(raw_ostream &OS, uint64_t Count,
                    const MCSubtargetInfo *) const override {
    // A whole zero word is NOP; inline byte data may also need a partial
    // word of padding before the next aligned instruction.
    OS.write_zeros(Count);
    return true;
  }
};
// Standalone llvm-mc must agree with code generation on FDE encoding.
class ObjectFileInfo final : public MCObjectFileInfo {
public:
  ObjectFileInfo(MCContext &Ctx, bool PIC, bool Large) {
    initMCObjectFileInfo(Ctx, PIC, Large);
    FDECFIEncoding = dwarf::DW_EH_PE_absptr;
  }
};
class AsmInfo final : public MCAsmInfoELF {
public:
  explicit AsmInfo(const MCTargetOptions &Opts) : MCAsmInfoELF(Opts) {
    CodePointerSize = CalleeSaveStackSlotSize = MinInstAlignment = 4;
    MaxInstLength = 8;
    CommentString = ";";
    SupportsDebugInformation = true;
    UsesCFIWithoutEH = true;
    addInitialFrameState(MCCFIInstruction::cfiDefCfa(nullptr, 15, 0));
    addInitialFrameState(MCCFIInstruction::createSameValue(nullptr, 14));
    addInitialFrameState(MCCFIInstruction::createSameValue(nullptr, 10));
    ExceptionsType = ExceptionHandling::None;
  }
};

class Emitter final : public MCCodeEmitter {
  const MCInstrInfo &II;
  const MCRegisterInfo &RI;

public:
  Emitter(const MCInstrInfo &II, MCContext &C)
      : II(II), RI(*C.getRegisterInfo()) {}
  void encodeInstruction(const MCInst &MI, SmallVectorImpl<char> &CB,
                         SmallVectorImpl<MCFixup> &Fixups,
                         const MCSubtargetInfo &) const override {
    auto reg = [&](unsigned I) -> uint32_t {
      return RI.getEncodingValue(MI.getOperand(I).getReg());
    };
    auto word = [&](uint32_t V) {
      char Bytes[4];
      support::endian::write32le(Bytes, V);
      CB.append(Bytes, Bytes + 4);
    };
    auto field = [&](unsigned I, Fixup Kind, unsigned Off = 0) -> uint32_t {
      const auto &Op = MI.getOperand(I);
      if (Op.isExpr()) {
        Fixups.push_back(MCFixup::create(Off, Op.getExpr(), Kind,
                                         Kind == PC26 || Kind == PC18));
        return 0;
      }
      uint32_t V = Op.getImm();
      if (Kind == HI22)
        return V >> 10;
      if (Kind == LO10)
        return V & 1023;
      return V & (Kind == PC26 ? 0x3ffffff : 0x3ffff);
    };
    switch (MI.getOpcode()) {
    case DCPU32::LI:
      word((22u << 26) | (reg(0) << 22) | field(1, HI22));
      word((20u << 26) | (reg(0) << 22) | (reg(0) << 18) | field(1, LO10, 4));
      return;
    case DCPU32::MOV:
      word((11u << 26) | (reg(0) << 22) | (reg(1) << 18) | (12u << 14));
      return;
    case DCPU32::RET:
      word((40u << 26) | (12u << 22) | (14u << 18));
      return;
    case DCPU32::JMPR:
    case DCPU32::CALLR:
      word((40u << 26) | ((MI.getOpcode() == DCPU32::JMPR ? 12u : 14u) << 22) |
           (reg(0) << 18));
      return;
    }
    unsigned Op = dcpu32::MachineOpcodes[MI.getOpcode()];
    if (!Op && MI.getOpcode() != DCPU32::NOP)
      report_fatal_error(Twine("unsupported DCPU32 instruction ") +
                         II.getName(MI.getOpcode()));
    uint32_t V = uint32_t(Op) << 26;
    if (Op == 41)
      V |= reg(0) << 22 | reg(2) << 18 | reg(3) << 14;
    else if (Op >= 1 && Op <= 17)
      V |= reg(0) << 22 | reg(1) << 18 | reg(2) << 14;
    else if (Op == 38 || Op == 39)
      V |= field(0, PC26);
    else if (Op >= 32 && Op <= 37)
      V |= reg(0) << 22 | reg(1) << 18 | field(2, PC18);
    else if (Op == 22 || Op == 23)
      V |= reg(0) << 22 | (MI.getOperand(1).getImm() & 0x3fffff);
    else if ((Op >= 18 && Op <= 31) || Op == 40)
      V |= reg(0) << 22 | reg(1) << 18 | (MI.getOperand(2).getImm() & 0x3ffff);
    else if (Op == 46)
      V |= reg(1) << 22 | (MI.getOperand(0).getImm() & 0x3ffff);
    else if (Op == 45)
      V |= reg(0) << 22 | (MI.getOperand(1).getImm() & 0x3ffff);
    word(V);
  }
};
class InstPrinter final : public MCInstPrinter {
public:
  using MCInstPrinter::MCInstPrinter;
  std::pair<const char *, uint64_t>
  getMnemonic(const MCInst &MI) const override {
    return {MII.getName(MI.getOpcode()).data(), 0};
  }
  void printInst(const MCInst *MI, uint64_t, StringRef Annot,
                 const MCSubtargetInfo &, raw_ostream &OS) override {
    auto print = [&](unsigned I) {
      const auto &O = MI->getOperand(I);
      if (O.isReg())
        OS << MRI.getName(O.getReg());
      else if (O.isImm())
        OS << O.getImm();
      else
        MAI.printExpr(OS, *O.getExpr());
    };
    StringRef N = MII.getName(MI->getOpcode());
    OS << '\t';
    if (N == "CALLR" || N == "JMPR") {
      OS << (N == "CALLR" ? "JALR L, " : "JALR ZERO, ");
      print(0);
      OS << ", 0";
    } else {
      OS << (N == "MOV" ? "SET" : N);
      unsigned Count = MII.get(MI->getOpcode()).getNumOperands();
      if (Count)
        OS << ' ';
      if (N.starts_with("LD") || N == "STW" || N == "STH" || N == "STB") {
        print(0);
        OS << ", [";
        print(1);
        auto Disp = MI->getOperand(2).getImm();
        if (Disp > 0)
          OS << '+';
        if (Disp)
          OS << Disp;
        OS << ']';
      } else
        for (unsigned I = 0; I < Count; ++I) {
          if (N == "CAS" && I == 1)
            continue;
          if (I)
            OS << ", ";
          print(I);
        }
    }
    printAnnotation(OS, Annot);
  }
};
} // namespace
void llvm::registerDCPU32MC(Target &T) {
  RegisterMCObjectFileInfo<ObjectFileInfo> ObjectInfo(T);
  TargetRegistry::RegisterMCInstrInfo(T, []() -> MCInstrInfo * {
    auto *I = new MCInstrInfo();
    InitDCPU32MCInstrInfo(I);
    return I;
  });
  TargetRegistry::RegisterMCRegInfo(T, [](const Triple &) -> MCRegisterInfo * {
    auto *R = new MCRegisterInfo();
    InitDCPU32MCRegisterInfo(R, DCPU32::L);
    return R;
  });
  TargetRegistry::RegisterMCSubtargetInfo(
      T, [](const Triple &TT, StringRef CPU, StringRef F) {
        if (CPU.empty())
          CPU = "generic";
        return createDCPU32MCSubtargetInfoImpl(TT, CPU, CPU, F);
      });
  TargetRegistry::RegisterMCAsmInfo(
      T,
      [](const MCRegisterInfo &, const Triple &, const MCTargetOptions &Opts)
          -> MCAsmInfo * { return new AsmInfo(Opts); });
  TargetRegistry::RegisterMCAsmBackend(
      T,
      [](const Target &, const MCSubtargetInfo &, const MCRegisterInfo &,
         const MCTargetOptions &) -> MCAsmBackend * { return new Backend(); });
  TargetRegistry::RegisterMCCodeEmitter(
      T, [](const MCInstrInfo &I, MCContext &C) -> MCCodeEmitter * {
        return new Emitter(I, C);
      });
  TargetRegistry::RegisterMCInstPrinter(
      T,
      [](const Triple &, unsigned Variant, const MCAsmInfo &A,
         const MCInstrInfo &I, const MCRegisterInfo &R) -> MCInstPrinter * {
        return Variant ? nullptr : new InstPrinter(A, I, R);
      });
}
