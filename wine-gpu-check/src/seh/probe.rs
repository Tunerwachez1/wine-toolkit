use serde_json::{Value, json};
use std::{
    ffi::c_void,
    mem,
    process::Command,
    ptr,
    sync::atomic::{AtomicU32, AtomicUsize, Ordering},
};
type H = *mut c_void;
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct RuntimeFunction {
    begin: u32,
    end: u32,
    unwind: u32,
}
#[repr(C, align(16))]
struct Context([u8; 1232]);
impl Context {
    fn zero() -> Self {
        Self([0; 1232])
    }
    fn get(&self, off: usize) -> u64 {
        u64::from_le_bytes(self.0[off..off + 8].try_into().unwrap())
    }
    fn set(&mut self, off: usize, v: u64) {
        self.0[off..off + 8].copy_from_slice(&v.to_le_bytes())
    }
    fn raw(&mut self) -> H {
        self.0.as_mut_ptr().cast()
    }
}
#[repr(C)]
struct HistoryEntry {
    image_base: u64,
    function: *mut RuntimeFunction,
}
#[repr(C)]
struct History {
    count: u32,
    hints: [u8; 4],
    low: u64,
    high: u64,
    entries: [HistoryEntry; 12],
}
#[repr(C)]
struct ExceptionRecord {
    code: u32,
    flags: u32,
    record: H,
    address: H,
    count: u32,
    pad: u32,
    info: [usize; 15],
}
#[repr(C)]
struct ExceptionPointers {
    record: *mut ExceptionRecord,
    context: H,
}
#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlLookupFunctionEntry(
        pc: u64,
        base: *mut u64,
        history: *mut History,
    ) -> *mut RuntimeFunction;
    fn RtlAddFunctionTable(table: *mut RuntimeFunction, count: u32, base: u64) -> u8;
    fn RtlDeleteFunctionTable(table: *mut RuntimeFunction) -> u8;
    fn RtlInstallFunctionTableCallback(
        id: u64,
        base: u64,
        length: u32,
        callback: unsafe extern "system" fn(u64, H) -> *mut RuntimeFunction,
        context: H,
        dll: *const u16,
    ) -> u8;
    fn RtlAddGrowableFunctionTable(
        handle: *mut H,
        table: *mut RuntimeFunction,
        count: u32,
        max: u32,
        base: u64,
        end: u64,
    ) -> i32;
    fn RtlGrowFunctionTable(handle: H, count: u32);
    fn RtlDeleteGrowableFunctionTable(handle: H);
    fn RtlVirtualUnwind(
        kind: u32,
        base: u64,
        pc: u64,
        func: *mut RuntimeFunction,
        ctx: H,
        data: *mut H,
        frame: *mut u64,
        pointers: H,
    ) -> H;
    fn RtlCaptureContext(context: H);
    fn RtlVirtualUnwind2(
        kind: u32,
        base: u64,
        pc: u64,
        func: *mut RuntimeFunction,
        ctx: H,
        machine_frame: *mut u8,
        data: *mut H,
        frame: *mut u64,
        pointers: H,
        low: *mut u64,
        high: *mut u64,
        handler: *mut H,
        flags: u32,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(p: H, size: usize, kind: u32, protect: u32) -> H;
    fn VirtualProtect(p: H, size: usize, protect: u32, old: *mut u32) -> i32;
    fn VirtualFree(p: H, size: usize, kind: u32) -> i32;
    fn GetModuleHandleA(name: *const u8) -> H;
    fn GetProcAddress(module: H, name: *const u8) -> H;
    fn AddVectoredExceptionHandler(
        first: u32,
        handler: unsafe extern "system" fn(*mut ExceptionPointers) -> i32,
    ) -> H;
    fn RemoveVectoredExceptionHandler(handle: H) -> u32;
    fn RaiseException(code: u32, flags: u32, count: u32, args: *const usize);
    fn SetErrorMode(mode: u32) -> u32;
    fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
}
std::arch::global_asm!(
    r#"
.text
.globl seh_static_frame
.def seh_static_frame; .scl 2; .type 32; .endef
.seh_proc seh_static_frame
seh_static_frame:
 sub rsp, 40
 .seh_stackalloc 40
 .seh_endprologue
 mov ecx, 0xe0421000
 xor edx, edx
 xor r8d, r8d
 xor r9d, r9d
 call RaiseException
 mov eax, 0x4242
 add rsp, 40
 ret
 .seh_handler seh_frame_handler, @except
.seh_endproc

.globl seh_unwind_roundtrip
.def seh_unwind_roundtrip; .scl 2; .type 32; .endef
.seh_proc seh_unwind_roundtrip
seh_unwind_roundtrip:
 sub rsp, 0x518
 .seh_stackalloc 0x518
 .seh_endprologue
 mov rcx, rsp
 lea rdx, [rip + seh_unwind_landing]
 xor r8d, r8d
 mov r9d, 0x5a17
 lea rax, [rsp + 0x40]
 mov [rsp + 0x20], rax
 mov qword ptr [rsp + 0x28], 0
 call RtlUnwindEx
 int3
seh_unwind_landing:
 add rsp, 0x518
 ret
 .seh_handler seh_unwind_handler, @unwind
.seh_endproc
"#
);
unsafe extern "system" {
    fn seh_static_frame() -> u64;
    fn seh_unwind_roundtrip() -> u64;
}
static OUTER: AtomicU32 = AtomicU32::new(0);
static INNER: AtomicU32 = AtomicU32::new(0);
static UNWIND_FLAGS: AtomicU32 = AtomicU32::new(0);
static CALLBACKS: AtomicU32 = AtomicU32::new(0);
static LIVE_JIT: AtomicUsize = AtomicUsize::new(0);
static LIVE_RESULT: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
unsafe extern "system" fn seh_frame_handler(
    rec: *mut ExceptionRecord,
    _frame: H,
    _ctx: H,
    _dispatch: H,
) -> i32 {
    let code = unsafe { (*rec).code };
    if code == 0xe0421000 {
        OUTER.fetch_add(1, Ordering::SeqCst);
        unsafe { RaiseException(0xe0421001, 0, 0, ptr::null()) };
        0
    } else if code == 0xe0421001 {
        INNER.fetch_add(1, Ordering::SeqCst);
        0
    } else {
        1
    }
}
#[unsafe(no_mangle)]
unsafe extern "system" fn seh_unwind_handler(
    rec: *mut ExceptionRecord,
    _frame: H,
    _ctx: H,
    _dispatch: H,
) -> i32 {
    UNWIND_FLAGS.fetch_or(unsafe { (*rec).flags }, Ordering::SeqCst);
    1
}
unsafe extern "system" fn veh(ep: *mut ExceptionPointers) -> i32 {
    let code = unsafe { (*(*ep).record).code };
    match code {
        0xe0422000 => {
            OUTER.fetch_add(1, Ordering::SeqCst);
            unsafe { RaiseException(0xe0422001, 0, 0, ptr::null()) };
            -1
        }
        0xe0422001 => {
            INNER.fetch_add(1, Ordering::SeqCst);
            -1
        }
        _ => 0,
    }
}
fn rec(out: &mut Vec<Value>, name: &str, passed: bool, value: Value) {
    out.push(json!({"test":name,"status":if passed{"PASS"}else{"FAIL"},"value":value}));
}
unsafe fn lookup(pc: u64) -> (*mut RuntimeFunction, u64) {
    let mut base = 0;
    let p = unsafe { RtlLookupFunctionEntry(pc, &mut base, ptr::null_mut()) };
    (p, base)
}
struct Region(H);
impl Region {
    fn new() -> Self {
        let p = unsafe { VirtualAlloc(ptr::null_mut(), 4096, 0x3000, 4) };
        assert!(!p.is_null(), "VirtualAlloc failed");
        Self(p)
    }
    fn base(&self) -> u64 {
        self.0 as u64
    }
    fn executable(&self) {
        let mut old = 0;
        assert_ne!(unsafe { VirtualProtect(self.0, 4096, 0x20, &mut old) }, 0);
    }
}
impl Drop for Region {
    fn drop(&mut self) {
        unsafe { VirtualFree(self.0, 0, 0x8000) };
    }
}
fn basic_region() -> (Region, RuntimeFunction) {
    let region = Region::new();
    unsafe {
        ptr::copy_nonoverlapping([1u8, 0, 0, 0].as_ptr(), region.0.cast::<u8>().add(0x100), 4)
    };
    (
        region,
        RuntimeFunction {
            begin: 0,
            end: 32,
            unwind: 0x100,
        },
    )
}
fn static_test(out: &mut Vec<Value>) {
    let mut context = Context::zero();
    unsafe {
        RtlCaptureContext(context.raw());
    }
    let (mut low, mut high) = (0usize, 0usize);
    unsafe {
        GetCurrentThreadStackLimits(&mut low, &mut high);
    }
    let captured_pc = context.get(248);
    rec(
        out,
        "capture.actual_context",
        context.get(152) >= low as u64
            && context.get(152) < high as u64
            && !unsafe { lookup(captured_pc) }.0.is_null(),
        json!({"rip":captured_pc,"rsp":context.get(152),"stack_low":low,"stack_high":high}),
    );
    let pc = seh_static_frame as *const () as u64 + 5;
    let (p, base) = unsafe { lookup(pc) };
    let expected = unsafe { GetModuleHandleA(ptr::null()) } as u64;
    let ok = !p.is_null()
        && base == expected
        && unsafe { base + (*p).begin as u64 <= pc && pc < base + (*p).end as u64 };
    rec(
        out,
        "static.lookup.range_and_image_base",
        ok,
        json!({"pc":pc,"image_base":base,"expected_base":expected}),
    );
    let mut history: History = unsafe { mem::zeroed() };
    let mut history_base = 0;
    let hp = unsafe { RtlLookupFunctionEntry(pc, &mut history_base, &mut history) };
    rec(
        out,
        "static.lookup.history_consistency",
        hp == p && history_base == base,
        json!({"same_entry":hp==p}),
    );
    let module = unsafe { GetModuleHandleA(c"ntdll.dll".as_ptr().cast()) };
    let raw = unsafe { GetProcAddress(module, c"RtlLookupFunctionTable".as_ptr().cast()) };
    if !raw.is_null() {
        let f: unsafe extern "system" fn(u64, *mut u64, *mut u32) -> *mut RuntimeFunction =
            unsafe { mem::transmute(raw) };
        let mut table_base = 0;
        let mut bytes = 0;
        let table = unsafe { f(pc, &mut table_base, &mut bytes) };
        let found = !table.is_null()
            && (p as usize) >= (table as usize)
            && (p as usize) + 12 <= table as usize + bytes as usize;
        out.push(json!({"test":"native_undocumented.RtlLookupFunctionTable.static","status":"OBSERVATION","value":{"contains_entry":found,"bytes":bytes,"image_base":table_base},"detail":"Exported native API; binary layout and internal callees are not a public Windows contract."}));
    }
}
fn dynamic_test(out: &mut Vec<Value>) {
    let (r, mut table) = basic_region();
    let b = r.base();
    rec(
        out,
        "dynamic.before_registration",
        unsafe { lookup(b + 8) }.0.is_null(),
        Value::Null,
    );
    let added = unsafe { RtlAddFunctionTable(&mut table, 1, b) };
    rec(out, "dynamic.add", added != 0, json!(added));
    if added == 0 {
        return;
    }
    let (p, base) = unsafe { lookup(b + 8) };
    rec(
        out,
        "dynamic.lookup",
        p == &mut table && base == b,
        json!({"image_base":base,"expected_base":b}),
    );
    rec(
        out,
        "dynamic.begin_inclusive",
        unsafe { lookup(b) }.0 == &mut table,
        Value::Null,
    );
    rec(
        out,
        "dynamic.end_exclusive",
        unsafe { lookup(b + 32) }.0.is_null(),
        Value::Null,
    );
    let deleted = unsafe { RtlDeleteFunctionTable(&mut table) };
    rec(out, "dynamic.delete", deleted != 0, json!(deleted));
    rec(
        out,
        "dynamic.after_delete",
        unsafe { lookup(b + 8) }.0.is_null(),
        Value::Null,
    );
    rec(
        out,
        "dynamic.double_delete",
        unsafe { RtlDeleteFunctionTable(&mut table) } == 0,
        Value::Null,
    );
}
unsafe extern "system" fn table_callback(_pc: u64, ctx: H) -> *mut RuntimeFunction {
    CALLBACKS.fetch_add(1, Ordering::SeqCst);
    ctx.cast()
}
fn callback_test(out: &mut Vec<Value>) {
    let (r, mut table) = basic_region();
    let b = r.base();
    let invalid = unsafe {
        RtlInstallFunctionTableCallback(
            b,
            b,
            32,
            table_callback,
            (&mut table as *mut RuntimeFunction).cast(),
            ptr::null(),
        )
    };
    rec(
        out,
        "callback.reject_invalid_identifier",
        invalid == 0,
        json!(invalid),
    );
    let id = b | 3;
    let add = unsafe {
        RtlInstallFunctionTableCallback(
            id,
            b,
            32,
            table_callback,
            (&mut table as *mut RuntimeFunction).cast(),
            ptr::null(),
        )
    };
    rec(out, "callback.install", add != 0, json!(add));
    if add == 0 {
        return;
    }
    CALLBACKS.store(0, Ordering::SeqCst);
    let (p, base) = unsafe { lookup(b + 8) };
    rec(
        out,
        "callback.lookup_and_invocation",
        p == &mut table && base == b && CALLBACKS.load(Ordering::SeqCst) == 1,
        json!({"calls":CALLBACKS.load(Ordering::SeqCst),"image_base":base}),
    );
    let calls = CALLBACKS.load(Ordering::SeqCst);
    rec(
        out,
        "callback.outside_range",
        unsafe { lookup(b + 32) }.0.is_null() && CALLBACKS.load(Ordering::SeqCst) == calls,
        Value::Null,
    );
    rec(
        out,
        "callback.delete",
        unsafe { RtlDeleteFunctionTable(id as *mut RuntimeFunction) } != 0,
        Value::Null,
    );
    rec(
        out,
        "callback.after_delete",
        unsafe { lookup(b + 8) }.0.is_null(),
        Value::Null,
    );
}
fn cache_test(out: &mut Vec<Value>) {
    // Only this disposable process's headers are changed, then restored.
    let module = unsafe { GetModuleHandleA(ptr::null()) };
    let pc = seh_static_frame as *const () as u64 + 5;
    let ntdll = unsafe { GetModuleHandleA(c"ntdll.dll".as_ptr().cast()) };
    let symbol = unsafe { GetProcAddress(ntdll, c"RtlLookupFunctionTable".as_ptr().cast()) };
    assert!(!symbol.is_null());
    let table_fn: unsafe extern "system" fn(u64, *mut u64, *mut u32) -> *mut RuntimeFunction =
        unsafe { mem::transmute(symbol) };
    let (mut base, mut len) = (0, 0);
    let initial = unsafe { table_fn(pc, &mut base, &mut len) };
    assert!(!initial.is_null());
    let dos = module.cast::<u8>();
    let pe_offset = unsafe { ptr::read_unaligned(dos.add(0x3c).cast::<u32>()) } as usize;
    let directory = unsafe { dos.add(pe_offset + 24 + 112 + 3 * 8).cast::<u32>() };
    let saved = unsafe { [ptr::read(directory), ptr::read(directory.add(1))] };
    let mut old = 0;
    assert_ne!(
        unsafe { VirtualProtect(directory.cast(), 8, 4, &mut old) },
        0
    );
    unsafe {
        ptr::write(directory, 0);
        ptr::write(directory.add(1), 0);
    }
    let (mut changed_base, mut changed_len) = (0, 0xdeadbeef);
    let changed = unsafe { table_fn(pc, &mut changed_base, &mut changed_len) };
    unsafe {
        ptr::write(directory, saved[0]);
        ptr::write(directory.add(1), saved[1]);
    }
    let mut ignored = 0;
    assert_ne!(
        unsafe { VirtualProtect(directory.cast(), 8, old, &mut ignored) },
        0
    );
    out.push(json!({"test":"native_undocumented.loaded_directory_cache","status":"OBSERVATION",
        "value":{"cached_after_header_clear":changed==initial && changed_len==len,
            "initial_bytes":len,"changed_bytes":changed_len,"changed_table_null":changed.is_null()},
        "detail":"Reproduces Wine's existing test_exception_directory todos; modifying loaded PE unwind headers is not a public registration API."}));
    let (original, image_base) = unsafe { lookup(pc) };
    assert!(!original.is_null());
    let mut dynamic = unsafe { *original };
    let added = unsafe { RtlAddFunctionTable(&mut dynamic, 1, image_base) };
    let selected = unsafe { lookup(pc) }.0;
    let deleted = if added != 0 {
        unsafe { RtlDeleteFunctionTable(&mut dynamic) }
    } else {
        0
    };
    out.push(json!({"test":"native_observation.static_table_precedence","status":"OBSERVATION",
        "value":{"registered":added,"selected_original_static_entry":selected==original,"deleted":deleted},
        "detail":"Additional dynamic registration is not a general override for an already-loaded image's static .pdata."}));
    rec(
        out,
        "cache.self_image_restored",
        unsafe { lookup(pc) }.0 == original,
        Value::Null,
    );
}

fn growable_test(out: &mut Vec<Value>) {
    let (r, t) = basic_region();
    let b = r.base();
    let mut table = [
        t,
        RuntimeFunction {
            begin: 64,
            end: 96,
            unwind: 0x100,
        },
    ];
    let mut handle = ptr::null_mut();
    let status =
        unsafe { RtlAddGrowableFunctionTable(&mut handle, table.as_mut_ptr(), 1, 2, b, b + 96) };
    rec(out, "growable.add", status == 0, json!({"ntstatus":status}));
    if status != 0 {
        return;
    }
    rec(
        out,
        "growable.initially_hidden",
        unsafe { lookup(b + 70) }.0.is_null(),
        Value::Null,
    );
    unsafe { RtlGrowFunctionTable(handle, 2) };
    rec(
        out,
        "growable.expanded_lookup",
        unsafe { lookup(b + 70) }.0 == &mut table[1],
        Value::Null,
    );
    unsafe { RtlDeleteGrowableFunctionTable(handle) };
    rec(
        out,
        "growable.after_delete",
        unsafe { lookup(b + 8) }.0.is_null(),
        Value::Null,
    );
}
unsafe extern "system" fn jit_callback() -> u64 {
    let mut ctx = Context::zero();
    unsafe { RtlCaptureContext(ctx.raw()) };
    let pc = ctx.get(248);
    let (f, b) = unsafe { lookup(pc) };
    if f.is_null() {
        return 0;
    }
    let mut data = ptr::null_mut();
    let mut frame = 0;
    unsafe {
        RtlVirtualUnwind(
            0,
            b,
            pc,
            f,
            ctx.raw(),
            &mut data,
            &mut frame,
            ptr::null_mut(),
        )
    };
    let jit = LIVE_JIT.load(Ordering::SeqCst) as u64;
    let pc = ctx.get(248);
    let (f, b) = unsafe { lookup(pc) };
    if !f.is_null() && b == jit {
        let old_rsp = ctx.get(152);
        unsafe {
            RtlVirtualUnwind(
                0,
                b,
                pc,
                f,
                ctx.raw(),
                &mut data,
                &mut frame,
                ptr::null_mut(),
            )
        };
        if ctx.get(152) == old_rsp + 48
            && ctx.get(248) != 0
            && !(jit..jit + 4096).contains(&ctx.get(248))
        {
            LIVE_RESULT.store(1, Ordering::SeqCst);
        }
    }
    0x7193
}
fn virtual_test(out: &mut Vec<Value>) {
    let r = Region::new();
    let b = r.base();
    let mut code = vec![0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0xb8];
    code.extend_from_slice(&(jit_callback as *const () as u64).to_le_bytes());
    code.extend_from_slice(&[0xff, 0xd0, 0x48, 0x83, 0xc4, 0x20, 0x5b, 0xc3]);
    let unwind = [1u8, 5, 2, 0, 5, 0x32, 1, 0x30];
    unsafe {
        ptr::copy_nonoverlapping(code.as_ptr(), r.0.cast(), code.len());
        ptr::copy_nonoverlapping(unwind.as_ptr(), r.0.cast::<u8>().add(0x100), unwind.len())
    };
    r.executable();
    let mut table = RuntimeFunction {
        begin: 0,
        end: code.len() as u32,
        unwind: 0x100,
    };
    assert_ne!(unsafe { RtlAddFunctionTable(&mut table, 1, b) }, 0);
    let mut stack = [0u64; 16];
    stack[4] = 0x1122334455667788;
    stack[5] = 0x12345678;
    let stack_base = stack.as_ptr() as u64;
    let mut ctx = Context::zero();
    ctx.set(152, stack_base);
    ctx.set(248, b + 15);
    let mut data = ptr::null_mut();
    let mut frame = 0;
    let handler = unsafe {
        RtlVirtualUnwind(
            0,
            b,
            b + 15,
            &mut table,
            ctx.raw(),
            &mut data,
            &mut frame,
            ptr::null_mut(),
        )
    };
    rec(
        out,
        "virtual.body.rip_rsp_rbx",
        ctx.get(248) == stack[5]
            && ctx.get(152) == stack_base + 48
            && ctx.get(144) == stack[4]
            && handler.is_null(),
        json!({"rip":ctx.get(248),"rsp_delta":ctx.get(152).wrapping_sub(stack_base),"rbx":ctx.get(144),"frame":frame}),
    );
    let mut ctx = Context::zero();
    ctx.set(152, stack_base);
    ctx.set(248, b + 1);
    stack[0] = 0xaabbccdd;
    stack[1] = 0x98765432;
    unsafe {
        RtlVirtualUnwind(
            0,
            b,
            b + 1,
            &mut table,
            ctx.raw(),
            &mut data,
            &mut frame,
            ptr::null_mut(),
        )
    };
    rec(
        out,
        "virtual.partial_prologue",
        ctx.get(248) == stack[1] && ctx.get(152) == stack_base + 16 && ctx.get(144) == stack[0],
        json!({"rsp_delta":ctx.get(152).wrapping_sub(stack_base)}),
    );
    let mut second = Context::zero();
    second.set(152, stack_base);
    second.set(248, b + 15);
    let status = unsafe {
        RtlVirtualUnwind2(
            0,
            b,
            b + 15,
            &mut table,
            second.raw(),
            ptr::null_mut(),
            &mut data,
            &mut frame,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            0,
        )
    };
    rec(
        out,
        "virtual2.optional_null_handler_output",
        status == 0
            && second.get(248) == stack[5]
            && second.get(152) == stack_base + 48
            && second.get(144) == stack[4],
        json!({"ntstatus":status,"rsp_delta":second.get(152).wrapping_sub(stack_base)}),
    );
    let mut leaf = Context::zero();
    leaf.set(152, stack_base);
    let mut handler = ptr::null_mut();
    let status = unsafe {
        RtlVirtualUnwind2(
            0,
            b,
            b + 128,
            ptr::null_mut(),
            leaf.raw(),
            ptr::null_mut(),
            &mut data,
            &mut frame,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut handler,
            0,
        )
    };
    rec(
        out,
        "virtual2.leaf_without_table",
        status == 0
            && leaf.get(248) == stack[0]
            && leaf.get(152) == stack_base + 8
            && handler.is_null(),
        json!({"ntstatus":status}),
    );
    LIVE_JIT.store(b as usize, Ordering::SeqCst);
    LIVE_RESULT.store(0, Ordering::SeqCst);
    let function: unsafe extern "system" fn() -> u64 = unsafe { mem::transmute(r.0) };
    let result = unsafe { function() };
    rec(
        out,
        "virtual.live_execution_and_two_frame_walk",
        result == 0x7193 && LIVE_RESULT.load(Ordering::SeqCst) == 1,
        json!({"return_value":result,"frame_walk_passed":LIVE_RESULT.load(Ordering::SeqCst)==1}),
    );
    rec(
        out,
        "virtual.cleanup",
        unsafe { RtlDeleteFunctionTable(&mut table) } != 0,
        Value::Null,
    );
}
fn dispatch_test(out: &mut Vec<Value>) {
    OUTER.store(0, Ordering::SeqCst);
    INNER.store(0, Ordering::SeqCst);
    let h = unsafe { AddVectoredExceptionHandler(1, veh) };
    assert!(!h.is_null());
    unsafe { RaiseException(0xe0422000, 0, 0, ptr::null()) };
    rec(
        out,
        "dispatch.nested_vectored_resume",
        OUTER.load(Ordering::SeqCst) == 1 && INNER.load(Ordering::SeqCst) == 1,
        json!({"outer":OUTER.load(Ordering::SeqCst),"inner":INNER.load(Ordering::SeqCst)}),
    );
    rec(
        out,
        "dispatch.remove_vectored",
        unsafe { RemoveVectoredExceptionHandler(h) } != 0,
        Value::Null,
    );
    OUTER.store(0, Ordering::SeqCst);
    INNER.store(0, Ordering::SeqCst);
    let marker = unsafe { seh_static_frame() };
    rec(
        out,
        "dispatch.nested_frame_handlers_resume",
        marker == 0x4242 && OUTER.load(Ordering::SeqCst) == 1 && INNER.load(Ordering::SeqCst) == 1,
        json!({"marker":marker,"outer":OUTER.load(Ordering::SeqCst),"inner":INNER.load(Ordering::SeqCst)}),
    );
}
fn unwind_test(out: &mut Vec<Value>) {
    UNWIND_FLAGS.store(0, Ordering::SeqCst);
    let value = unsafe { seh_unwind_roundtrip() };
    let flags = UNWIND_FLAGS.load(Ordering::SeqCst);
    rec(
        out,
        "unwind.RtlUnwindEx.target_and_return_value",
        value == 0x5a17,
        json!({"return_value":value}),
    );
    rec(
        out,
        "unwind.termination_handler_flags",
        flags & 2 != 0 && flags & 0x20 != 0,
        json!({"exception_flags":flags}),
    );
}
fn benchmark() {
    let pc = seh_static_frame as *const () as u64 + 5;
    let mut results = Vec::new();
    for threads in [1usize, 4] {
        for round in 0..5 {
            let now = std::time::Instant::now();
            let hits = std::thread::scope(|scope| {
                let mut workers = Vec::new();
                for _ in 0..threads {
                    workers.push(scope.spawn(move || {
                        let mut hits = 0usize;
                        for _ in 0..500_000 {
                            let (entry, _) = unsafe { lookup(std::hint::black_box(pc)) };
                            hits += usize::from(!entry.is_null());
                            std::hint::black_box(entry);
                        }
                        hits
                    }));
                }
                workers
                    .into_iter()
                    .map(|worker| worker.join().unwrap())
                    .sum::<usize>()
            });
            let calls = threads * 500_000;
            assert_eq!(hits, calls);
            results.push(json!({"threads":threads,"round":round,"calls":calls,
                "nanoseconds_per_call":now.elapsed().as_nanos() as f64 / calls as f64}));
        }
    }
    println!(
        "{}",
        json!({"benchmark":"RtlLookupFunctionEntry.static","results":results})
    );
}

pub fn main() {
    unsafe { SetErrorMode(3) };
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--bench") {
        benchmark();
        return;
    }
    let groups = [
        "static", "dynamic", "callback", "growable", "virtual", "dispatch", "unwind", "cache",
    ];
    let mut tests = vec![];
    if let Some(i) = args.iter().position(|a| a == "--child") {
        match args.get(i + 1).map(String::as_str) {
            Some("static") => static_test(&mut tests),
            Some("dynamic") => dynamic_test(&mut tests),
            Some("callback") => callback_test(&mut tests),
            Some("growable") => growable_test(&mut tests),
            Some("virtual") => virtual_test(&mut tests),
            Some("dispatch") => dispatch_test(&mut tests),
            Some("unwind") => unwind_test(&mut tests),
            Some("cache") => cache_test(&mut tests),
            _ => std::process::exit(2),
        }
    } else {
        for group in groups {
            match Command::new(std::env::current_exe().unwrap()).args(["--child",group]).output(){Ok(out)if out.status.success()=>match serde_json::from_slice::<Value>(&out.stdout){Ok(v)=>{if let Some(rows)=v["tests"].as_array(){tests.extend(rows.iter().cloned())}else{tests.push(json!({"test":group,"status":"FAIL","detail":"Missing child test array"}))}},Err(e)=>tests.push(json!({"test":group,"status":"FAIL","detail":e.to_string()}))},Ok(out)=>tests.push(json!({"test":group,"status":"FAIL","exit_code":out.status.code(),"stderr":String::from_utf8_lossy(&out.stderr)})),Err(e)=>tests.push(json!({"test":group,"status":"FAIL","detail":e.to_string()}))}
        }
    }
    let failed = tests.iter().any(|t| t["status"] == "FAIL");
    println!(
        "{}",
        json!({"schema":1,"architecture":"x64","tests":tests,"passed":!failed})
    );
    if failed {
        std::process::exit(1)
    }
}
