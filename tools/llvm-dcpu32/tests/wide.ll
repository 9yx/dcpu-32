; core's decimal formatting divides u128; signed integer parsing checks
; multiplication overflow while retaining both the low product and the flag.
define i128 @wide_quotient(i128 %a, i128 %b) {
  %q = udiv i128 %a, %b
  ret i128 %q
}

declare {i64, i1} @llvm.smul.with.overflow.i64(i64, i64)

define i64 @checked_product(i64 %a, i64 %b, ptr %overflow) {
  %pair = call {i64, i1} @llvm.smul.with.overflow.i64(i64 %a, i64 %b)
  %product = extractvalue {i64, i1} %pair, 0
  %flag = extractvalue {i64, i1} %pair, 1
  store i1 %flag, ptr %overflow
  ret i64 %product
}

; (2^128 - 1) / (2^64 + 1) = 2^64 - 1. A checked i64::MAX * 2
; reports overflow and leaves -2 in the low word pair.
@pair_a = global i64 18446744067267100673, align 8
@pair_b = global i64 8589934591, align 8
@input = global i128 340282366920938463463374607431768211455, align 16
@above_one_f64 = global double 0x3ff0000002000000, align 8
@above_one_f32 = global float 0x3ff0008000000000, align 4
@negative_zero = global double -0.0, align 8
@wide_cast_input = global double 0x4630000000000000, align 8
@remainder_input = global double -7.5, align 8
declare double @llvm.fma.f64(double, double, double)
declare float @llvm.fma.f32(float, float, float)
declare double @llvm.minimumnum.f64(double, double)
declare double @llvm.maximumnum.f64(double, double)

define void @_start() {
  %flag = alloca i8, align 4
  %n = load volatile i128, ptr @input, align 16
  %q = call i128 @wide_quotient(i128 %n, i128 18446744073709551617)
  %quot_ok = icmp eq i128 %q, 18446744073709551615
  %low = call i64 @checked_product(i64 9223372036854775807, i64 2, ptr %flag)
  %f = load i1, ptr %flag
  %lo_ok = icmp eq i64 %low, -2
  %ok = and i1 %lo_ok, %quot_ok
  %all = and i1 %ok, %f
  ; Fused (1+e)*(1-e)-1 leaves -e^2. Rounding the product first
  ; would instead return zero for both inputs.
  %da = load volatile double, ptr @above_one_f64
  %dr = call double @llvm.fma.f64(double %da, double 0x3feffffffc000000, double -1.0)
  %double_ok = fcmp oeq double %dr, 0xbc90000000000000
  %fa = load volatile float, ptr @above_one_f32
  %fr = call float @llvm.fma.f32(float %fa, float 0x3fefff0000000000, float -1.0)
  %float_ok = fcmp oeq float %fr, 0xbe50000000000000
  %fused = and i1 %double_ok, %float_ok
  ; IEEE number extrema distinguish positive and negative zero.
  %zero = load volatile double, ptr @negative_zero
  %min = call double @llvm.minimumnum.f64(double 0.0, double %zero)
  %max = call double @llvm.maximumnum.f64(double %zero, double 0.0)
  %min_bits = bitcast double %min to i64
  %max_bits = bitcast double %max to i64
  %min_ok = icmp eq i64 %min_bits, -9223372036854775808
  %max_ok = icmp eq i64 %max_bits, 0
  %extrema = and i1 %min_ok, %max_ok
  %integers_and_fma = and i1 %all, %fused
  %previous_ok = and i1 %integers_and_fma, %extrema
  %as_double = uitofp i128 %n to double
  %to_double_ok = fcmp oeq double %as_double, 0x47f0000000000000
  %source = load volatile double, ptr @wide_cast_input, align 8
  %as_integer = fptoui double %source to i128
  %to_integer_ok = icmp eq i128 %as_integer, 1267650600228229401496703205376
  %casts_ok = and i1 %to_double_ok, %to_integer_ok
  %dividend = load volatile double, ptr @remainder_input, align 8
  %remainder = frem double %dividend, 2.0
  %remainder_ok = fcmp oeq double %remainder, -1.5
  %soft_ok = and i1 %casts_ok, %remainder_ok
  ; Both the carry and borrow from the low word change the high word.
  %a = load volatile i64, ptr @pair_a
  %b = load volatile i64, ptr @pair_b
  %sum = add i64 %a, %b
  %difference = sub i64 %a, %b
  %sum_ok = icmp eq i64 %sum, 2147483648
  %difference_ok = icmp eq i64 %difference, 18446744058677166082
  %pair_ok = and i1 %sum_ok, %difference_ok
  %other_ok = and i1 %previous_ok, %soft_ok
  %passed = and i1 %other_ok, %pair_ok
  %c = select i1 %passed, i32 87, i32 78
  call {i32, i32} asm sideeffect "SYS", "={EX},={B},0,1,~{A},~{C},~{X},~{Y},~{memory}"(i32 1, i32 %c)
  call {i32, i32} asm sideeffect "SYS", "={EX},={B},0,1,~{A},~{C},~{X},~{Y},~{memory}"(i32 0, i32 0)
  unreachable
}
