class DCPUReg<string name, bits<4> encoding> : Register<name> {
  let Namespace = "DCPU32";
  let HWEncoding{3-0} = encoding;
  let DwarfNumbers = [!cast<int>(encoding)];
}
def A    : DCPUReg<"A", 0>;
def B    : DCPUReg<"B", 1>;
def C    : DCPUReg<"C", 2>;
def X    : DCPUReg<"X", 3>;
def Y    : DCPUReg<"Y", 4>;
def Z    : DCPUReg<"Z", 5>;
def I    : DCPUReg<"I", 6>;
def J    : DCPUReg<"J", 7>;
def R8   : DCPUReg<"R8", 8>;
def R9   : DCPUReg<"R9", 9>;
def R10  : DCPUReg<"R10", 10>;
def EX   : DCPUReg<"EX", 11>;
def ZERO : DCPUReg<"ZERO", 12>;
def TP   : DCPUReg<"TP", 13>;
def L    : DCPUReg<"L", 14>;
def SP   : DCPUReg<"SP", 15>;

def GPR : RegisterClass<"DCPU32", [i32], 32,
    (add A, B, C, X, Y, Z, I, J, R8, R9, R10, EX, ZERO, TP, L, SP)>;
def CSR : CalleeSavedRegs<(add I, J, R8, R9, R10, L)>;
def CSR_Call : CalleeSavedRegs<(add I, J, R8, R9, R10, TP, SP, ZERO)>;
