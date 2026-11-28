target datalayout = "e-m:e-p:32:32-i64:64-n32-S128"

; The address escapes, so a real 192 KiB, 64-aligned frame is required.
declare i32 @readback(ptr, i32)

define i32 @frame_check(i32 %a, i32 %b, i32 %c, i32 %d, i32 %fifth) noinline {
  %buf = alloca [196608 x i8], align 64
  %last = getelementptr i8, ptr %buf, i32 196604
  store volatile i32 %fifth, ptr %last, align 4
  %sum = call i32 @readback(ptr %buf, i32 196604)
  %result = add i32 %sum, %a
  ret i32 %result
}
define i32 @dynamic_check(i32 %n, i32 %unused, i32 %unused2, i32 %unused3, i32 %arg5) noinline {
  %fixed = alloca [128 x i8], align 64
  %vla = alloca i8, i32 %n, align 16
  store volatile i32 %arg5, ptr %vla, align 4
  %r = load volatile i32, ptr %vla, align 4
  store volatile i32 %r, ptr %fixed, align 4
  %sum = call i32 @readback(ptr %fixed, i32 0)
  ret i32 %sum
}
