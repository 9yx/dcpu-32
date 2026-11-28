; Link applications that use these operations with the corresponding native
; compiler runtime. This compile-only probe deliberately defines no helpers.
define float @add(float %a, float %b) {
  %r = fadd float %a, %b
  ret float %r
}
define double @multiply(double %a, double %b) {
  %r = fmul double %a, %b
  ret double %r
}
define i1 @less(double %a, double %b) {
  %r = fcmp olt double %a, %b
  ret i1 %r
}
define i64 @signed_divide(i64 %a, i64 %b) {
  %r = sdiv i64 %a, %b
  ret i64 %r
}
define i32 @to_unsigned(float %a) {
  %r = fptoui float %a to i32
  ret i32 %r
}
declare void @llvm.memcpy.p0.p0.i32(ptr, ptr, i32, i1 immarg)
define void @copy(ptr %dst, ptr %src, i32 %count) {
  call void @llvm.memcpy.p0.p0.i32(ptr %dst, ptr %src, i32 %count, i1 false)
  ret void
}
