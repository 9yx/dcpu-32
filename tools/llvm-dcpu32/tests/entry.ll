target triple = "unknown-unknown-elf"
@mixptr = global ptr @rust_mix, align 4
@byte = global i8 0, align 1
@half = global i16 0, align 2
declare i32 @rust_mix(i32, i32, i32, i32, i32, i32)
declare i32 @rust_predicates(i32, i32)
declare i32 @rust_soft_float()
declare i32 @rust_mul_overflow(i32, i32)

define i32 @memory(i32 %value) noinline {
  %lo = trunc i32 %value to i8
  %both = trunc i32 %value to i16
  store volatile i8 %lo, ptr @byte
  store volatile i16 %both, ptr @half
  %b = load volatile i8, ptr @byte
  %s = load volatile i16, ptr @half
  %sb = sext i8 %b to i32
  %sh = sext i16 %s to i32
  %b2 = load volatile i8, ptr @byte
  %s2 = load volatile i16, ptr @half
  %ub = zext i8 %b2 to i32
  %uh = zext i16 %s2 to i32
  %n1 = add i32 %sb, %sh
  %n2 = add i32 %ub, %uh
  %out = xor i32 %n1, %n2
  ret i32 %out
}

define void @_start() {
  %fn = load volatile ptr, ptr @mixptr
  %r = call i32 %fn(i32 4288706880, i32 2147483681, i32 17, i32 4660,
                     i32 2147483681, i32 4288706880)
  %mix_ok = icmp eq i32 %r, 1465347733
  %p = call i32 @rust_predicates(i32 -1, i32 0)
  %q = call i32 @rust_predicates(i32 19, i32 19)
  %p_ok = icmp eq i32 %p, 242
  %q_ok = icmp eq i32 %q, 681
  %mem = call i32 @memory(i32 33153)
  %mem_ok = icmp eq i32 %mem, -64768
  %pqs = and i1 %p_ok, %q_ok
  %mm = and i1 %mix_ok, %mem_ok
  %ok = and i1 %pqs, %mm
  %soft = call i32 @rust_soft_float()
  %neither = call i32 @rust_mul_overflow(i32 -2147483648, i32 1)
  %unsigned = call i32 @rust_mul_overflow(i32 -1, i32 -1)
  %signed = call i32 @rust_mul_overflow(i32 2147483647, i32 2)
  %both = call i32 @rust_mul_overflow(i32 -2147483648, i32 -1)
  %n_ok = icmp eq i32 %neither, 0
  %u_ok = icmp eq i32 %unsigned, 1
  %s_ok = icmp eq i32 %signed, 2
  %b_ok = icmp eq i32 %both, 3
  %nu = and i1 %n_ok, %u_ok
  %sb = and i1 %s_ok, %b_ok
  %mul_ok = and i1 %nu, %sb
  %all_ok = and i1 %ok, %mul_ok
  %byte = select i1 %all_ok, i32 %soft, i32 78
  ; Development supervisor, service 1 writes B, service 0 halts.
  call {i32, i32} asm sideeffect "SYS", "={EX},={B},0,1,~{A},~{C},~{X},~{Y},~{memory}"(i32 1, i32 %byte)
  call {i32, i32} asm sideeffect "SYS", "={EX},={B},0,1,~{A},~{C},~{X},~{Y},~{memory}"(i32 0, i32 0)
  unreachable
}
