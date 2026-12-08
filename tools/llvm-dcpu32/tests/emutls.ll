%control = type { i32, i32, ptr, ptr }

@values = thread_local global [2 x i32] [i32 17, i32 42], align 16
@zero = thread_local global i32 0, align 4
@storage = internal global [2 x i32] zeroinitializer, align 16
@zero_storage = internal global i32 0, align 4

; Test double for the runtime ABI in this single-threaded emulator probe.
define ptr @__emutls_get_address(ptr %descriptor) {
entry:
  %size = load i32, ptr %descriptor
  %align_address = getelementptr %control, ptr %descriptor, i32 0, i32 1
  %alignment = load i32, ptr %align_address
  %location = getelementptr %control, ptr %descriptor, i32 0, i32 2
  %current = load ptr, ptr %location
  %template_address = getelementptr %control, ptr %descriptor, i32 0, i32 3
  %template = load ptr, ptr %template_address
  %zero_template = icmp eq ptr %template, null
  br i1 %zero_template, label %zero_init, label %copy_init

zero_init:
  %zero_size_ok = icmp eq i32 %size, 4
  %zero_align_ok = icmp eq i32 %alignment, 4
  %zero_ok = and i1 %zero_size_ok, %zero_align_ok
  br i1 %zero_ok, label %return_zero, label %invalid

return_zero:
  ret ptr @zero_storage

copy_init:
  %size_ok = icmp eq i32 %size, 8
  %align_ok = icmp eq i32 %alignment, 16
  %layout_ok = and i1 %size_ok, %align_ok
  br i1 %layout_ok, label %check_location, label %invalid

check_location:
  %initialized = icmp eq ptr %current, @storage
  br i1 %initialized, label %return_storage, label %initialize

initialize:
  %initial = load [2 x i32], ptr %template
  store [2 x i32] %initial, ptr @storage
  store ptr @storage, ptr %location
  br label %return_storage

return_storage:
  ret ptr @storage

invalid:
  call {i32, i32} asm sideeffect "SYS", "={EX},={B},0,1,~{A},~{C},~{X},~{Y},~{memory}"(i32 0, i32 0)
  unreachable
}

define void @_start() {
entry:
  %first = load volatile i32, ptr @values
  %second = load volatile i32, ptr getelementptr ([2 x i32], ptr @values, i32 0, i32 1)
  %initial_zero = load volatile i32, ptr @zero
  store volatile i32 43, ptr getelementptr ([2 x i32], ptr @values, i32 0, i32 1)
  %modified = load volatile i32, ptr getelementptr ([2 x i32], ptr @values, i32 0, i32 1)
  %first_ok = icmp eq i32 %first, 17
  %second_ok = icmp eq i32 %second, 42
  %zero_ok = icmp eq i32 %initial_zero, 0
  %modified_ok = icmp eq i32 %modified, 43
  %initial_ok = and i1 %first_ok, %second_ok
  %storage_ok = and i1 %zero_ok, %modified_ok
  %passed = and i1 %initial_ok, %storage_ok
  %c = select i1 %passed, i32 84, i32 78
  call {i32, i32} asm sideeffect "SYS", "={EX},={B},0,1,~{A},~{C},~{X},~{Y},~{memory}"(i32 1, i32 %c)
  call {i32, i32} asm sideeffect "SYS", "={EX},={B},0,1,~{A},~{C},~{X},~{Y},~{memory}"(i32 0, i32 0)
  unreachable
}
