target datalayout = "e-m:e-p:32:32-i64:64-n32-S128"

; The address escapes, so a real 192 KiB, 64-aligned frame is required.
declare i32 @readback(ptr, i32)
declare i1 @frame_is_current(ptr, ptr)
declare void @clobber_volatile()
declare ptr @llvm.frameaddress.p0(i32 immarg)
declare ptr @llvm.returnaddress(i32 immarg)

define i32 @frame_check(i32 %a, i32 %b, i32 %c, i32 %d, i32 %fifth) noinline {
  %buf = alloca [196608 x i8], align 64
  %last = getelementptr i8, ptr %buf, i32 196604
  store volatile i32 %fifth, ptr %last, align 4
  %sum = call i32 @readback(ptr %buf, i32 196604)
  %result = add i32 %sum, %a
  ret i32 %result
}
define i32 @dynamic_check(i32 %n, i32 %unused, i32 %unused2, i32 %unused3, i32 %arg5) noinline {
  %before = call ptr @llvm.frameaddress.p0(i32 0)
  %fixed = alloca [128 x i8], align 64
  %vla = alloca i8, i32 %n, align 16
  store volatile i32 %arg5, ptr %vla, align 4
  %r = load volatile i32, ptr %vla, align 4
  store volatile i32 %r, ptr %fixed, align 4
  %sum = call i32 @readback(ptr %fixed, i32 0)
  %after = call ptr @llvm.frameaddress.p0(i32 0)
  %stable = icmp eq ptr %before, %after
  %current = call zeroext i1 @frame_is_current(ptr %after, ptr %vla)
  %ok = and i1 %stable, %current
  %result = select i1 %ok, i32 %sum, i32 0
  ret i32 %result
}

define ptr @leaf_frame_address() noinline {
  %frame = call ptr @llvm.frameaddress.p0(i32 0)
  ret ptr %frame
}

define ptr @leaf_return_address() noinline {
  %link = call ptr @llvm.returnaddress(i32 0)
  ret ptr %link
}

; Both paths require the link from function entry after an observable call.
define ptr @nested_return_address(i32 %mode) noinline {
  %test = icmp eq i32 %mode, 0
  br i1 %test, label %single, label %double
single:
  call void @clobber_volatile()
  %single_link = call ptr @llvm.returnaddress(i32 0)
  ret ptr %single_link
double:
  call void @clobber_volatile()
  call void @clobber_volatile()
  %double_link = call ptr @llvm.returnaddress(i32 0)
  ret ptr %double_link
}

define i32 @unavailable_addresses() noinline {
  %frame = call ptr @llvm.frameaddress.p0(i32 1)
  %link = call ptr @llvm.returnaddress(i32 2)
  %no_frame = icmp eq ptr %frame, null
  %no_link = icmp eq ptr %link, null
  %ok = and i1 %no_frame, %no_link
  %result = zext i1 %ok to i32
  ret i32 %result
}
