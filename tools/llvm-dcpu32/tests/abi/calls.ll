; This module calls a hand-written verifier and supplies two functions it can
; call back. No ABI decision on the assembly side is made by the backend.
target datalayout = "e-m:e-p:32:32-i64:64-n32-S128"
%Pair = type { i32, i32 }
declare void @llvm.va_start.p0(ptr)
declare void @llvm.va_end.p0(ptr)
declare i1 @atomic_probe(ptr)

define i64 @callback(i32 %tag, i64 %n, i32 %tail) noinline {
  %ok = icmp eq i32 %tag, 89
  %tail64 = zext i32 %tail to i64
  %r = add i64 %n, %tail64
  %sel = select i1 %ok, i64 %r, i64 0
  ret i64 %sel
}
define void @sret_init(ptr sret(%Pair) %p, i32 %v) noinline {
  store i32 %v, ptr %p, align 4
  %hi = getelementptr %Pair, ptr %p, i32 0, i32 1
  store i32 42, ptr %hi, align 4
  ret void
}
define i32 @mutate(ptr byval(%Pair) align 4 %p) noinline {
  %old = load i32, ptr %p, align 4
  store volatile i32 99, ptr %p, align 4
  ret i32 %old
}
define i32 @var(i32 %tag, ...) noinline {
  %cursor = alloca ptr, align 4
  call void @llvm.va_start.p0(ptr %cursor)
  %wide = va_arg ptr %cursor, i64
  %extra = va_arg ptr %cursor, i32
  call void @llvm.va_end.p0(ptr %cursor)
  %w = icmp eq i64 %wide, 1234605616436508552
  %t = icmp eq i32 %extra, 117
  %ik = and i1 %w, %t
  %answer = select i1 %ik, i32 72, i32 6
  ret i32 %answer
}
define i32 @_start(ptr %bridge) noinline {
  %p = alloca %Pair, align 4
  call void @sret_init(ptr sret(%Pair) %p, i32 34)
  %before = call i32 @mutate(ptr byval(%Pair) align 4 %p)
  %after = load i32, ptr %p
  %v = call i32 (i32, ...) @var(i32 3, i64 1234605616436508552, i32 117)
  %h = call i64 %bridge(i32 33, i64 1234605616436508552, i32 12, ptr @callback, ptr @sret_init, i8 signext -12, i16 zeroext 48879)
  %c = icmp eq i64 %h, 344026889981
  %c1 = icmp eq i32 %before, 34
  %c2 = icmp eq i32 %after, 34
  %c3 = icmp eq i32 %v, 72
  ; Failure bytes identify host bridge, byval input, copy isolation, or va_arg.
  %r1 = select i1 %c, i32 80, i32 72
  %r2 = select i1 %c1, i32 %r1, i32 66
  %r3 = select i1 %c2, i32 %r2, i32 67
  %out = select i1 %c3, i32 %r3, i32 86
  %atomic_ok = call i1 @atomic_probe(ptr %p)
  %result = select i1 %atomic_ok, i32 %out, i32 65
  ret i32 %result
}
