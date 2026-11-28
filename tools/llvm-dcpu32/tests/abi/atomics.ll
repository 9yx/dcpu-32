target datalayout = "e-m:e-p:32:32-i64:64-n32-S128"

; Keep an isolated RMW so the test can require CAS in its actual assembly.
define i32 @fetch_add(ptr %p, i32 %n) noinline {
  %old = atomicrmw add ptr %p, i32 %n monotonic, align 4
  ret i32 %old
}

; Test SSA return values and the final memory word independently. A failed
; comparison must return the actual old word as well as leave it intact.
define i1 @atomic_probe(ptr %p) noinline {
  store atomic i32 19, ptr %p seq_cst, align 4
  %load = load atomic i32, ptr %p acquire, align 4
  %success = cmpxchg ptr %p, i32 19, i32 43 acq_rel acquire, align 4
  %sval = extractvalue { i32, i1 } %success, 0
  %s = extractvalue { i32, i1 } %success, 1
  %failed = cmpxchg ptr %p, i32 19, i32 777 acq_rel acquire, align 4
  %fval = extractvalue { i32, i1 } %failed, 0
  %f = extractvalue { i32, i1 } %failed, 1
  %sum = call i32 @fetch_add(ptr %p, i32 5)
  %swap = atomicrmw xchg ptr %p, i32 287454020 seq_cst, align 4
  fence seq_cst

  ; The word starts at 0x11223344. The byte RMW changes only byte 1.
  %byte = getelementptr i8, ptr %p, i32 1
  %oldbyte = atomicrmw add ptr %byte, i8 1 monotonic, align 1
  %bv = load atomic i8, ptr %byte monotonic, align 1
  %half = getelementptr i8, ptr %p, i32 2
  store atomic i16 -21555, ptr %half release, align 2
  %halfres = cmpxchg ptr %half, i16 -21555, i16 258 seq_cst seq_cst, align 2
  %hv = extractvalue { i16, i1 } %halfres, 0
  %hs = extractvalue { i16, i1 } %halfres, 1
  %final = load atomic i32, ptr %p seq_cst, align 4

  %t0 = icmp eq i32 %load, 19
  %t1 = icmp eq i32 %sval, 19
  %t2 = icmp eq i32 %fval, 43
  %t3 = icmp eq i32 %sum, 43
  %t4 = icmp eq i32 %swap, 48
  %t5 = icmp eq i8 %oldbyte, 51
  %t6 = icmp eq i8 %bv, 52
  %t7 = icmp eq i16 %hv, -21555
  %t8 = icmp eq i32 %final, 16921668
  %a0 = and i1 %t0, %t1
  %a1 = and i1 %a0, %t2
  %a2 = and i1 %a1, %t3
  %a3 = and i1 %a2, %t4
  %a4 = and i1 %a3, %t5
  %a5 = and i1 %a4, %t6
  %a6 = and i1 %a5, %t7
  %a7 = and i1 %a6, %t8
  %a8 = and i1 %a7, %hs
  %a9 = and i1 %a8, %s
  %notfailed = xor i1 %f, true
  %all = and i1 %notfailed, %a9
  ret i1 %all
}
