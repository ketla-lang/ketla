//! Freestanding x86-64 Linux runtime for generated Ketla programs.
//!
//! All functions follow the backend's own calling convention: arguments are
//! pushed on the stack in source order (so the last argument is on top), and
//! the result is returned in `rax`. The runtime never uses libc.

use crate::x86::{Assembler, Cond, Reg, Xmm};

pub const START: &str = "_start";
pub const MAIN: &str = "ketla_main";
pub const ALLOC: &str = "ketla_alloc";
pub const PUSH_FRAME: &str = "ketla_push_frame";
pub const POP_FRAME: &str = "ketla_pop_frame";
pub const RUNTIME_ERROR: &str = "ketla_runtime_error";
pub const DIV_I32: &str = "ketla_div_i32";
pub const MOD_I32: &str = "ketla_mod_i32";
pub const DIV_I64: &str = "ketla_div_i64";
pub const MOD_I64: &str = "ketla_mod_i64";
pub const STR_EQ: &str = "ketla_str_eq";
pub const PRINTLN_INT: &str = "ketla_println_int";
pub const PRINTLN_BOOL: &str = "ketla_println_bool";
pub const PRINTLN_STR: &str = "ketla_println_str";
pub const PRINTLN_F32: &str = "ketla_println_f32";
pub const PRINTLN_F64: &str = "ketla_println_f64";
pub const OUT_STREAM_INSTANCE: &str = "ketla_out_stream_instance";
pub const ERR_STREAM_INSTANCE: &str = "ketla_err_stream_instance";
pub const OBJECT_GET_CLASS: &str = "ketla_object_get_class";
pub const OBJECT_HASH_CODE: &str = "ketla_object_hash_code";
pub const OBJECT_EQUALS: &str = "ketla_object_equals";
pub const ARRAY_NEW: &str = "ketla_array_new";
pub const ARRAY_AT: &str = "ketla_array_at";
pub const STDOUT_FD: u32 = 1;
pub const STDERR_FD: u32 = 2;

const WRITE: &str = "ketla_write";
pub const WRITE_CSTR: &str = "ketla_write_cstr";
const WRITE_U64: &str = "ketla_write_u64";
const WRITE_I64: &str = "ketla_write_i64";
const PRINT_DOUBLE: &str = "ketla_print_double";
const FATAL: &str = "ketla_fatal";
pub const BAD_DISPATCH: &str = "ketla_bad_generic_dispatch";

const ARENA_CUR: &str = "ketla_arena_cur";
const ARENA_END: &str = "ketla_arena_end";
const FRAME_COUNT: &str = "ketla_frame_count";
const FRAMES: &str = "ketla_frames";

const S_NEWLINE: &str = "ketla_str_newline";
const S_INDENT: &str = "ketla_str_indent";
const S_PREFIX: &str = "ketla_str_runtime_prefix";
const S_OPEN: &str = "ketla_str_openparen";
const S_COLON: &str = "ketla_str_colon";
const S_CLOSE: &str = "ketla_str_rparen";
const S_MAIN_FRAME: &str = "ketla_str_main_frame";
const S_TRUE: &str = "ketla_str_true";
const S_FALSE: &str = "ketla_str_false";
const S_NAN: &str = "ketla_str_nan";
const S_INF: &str = "ketla_str_inf";
const S_DOT: &str = "ketla_str_dot";
const S_ZERO: &str = "ketla_str_zero";
const S_MINUS: &str = "ketla_str_minus";
const S_ZERO_DOT: &str = "ketla_str_zero_dot";
const S_ZEROS: &str = "ketla_str_zeros";
const S_E: &str = "ketla_str_e";
const S_PLUS: &str = "ketla_str_plus";
const S_BAD_DISPATCH: &str = "ketla_msg_bad_dispatch";
const M_DIVZERO: &str = "ketla_msg_divzero";
const M_STACK: &str = "ketla_msg_stackoverflow";
const M_OOM: &str = "ketla_msg_oom";
const M_ARRAY_LENGTH: &str = "ketla_msg_array_length";
const M_ARRAY_BOUNDS: &str = "ketla_msg_array_bounds";

fn arg_off(n: usize, index: usize) -> i32 {
    16 + 8 * (n - 1 - index) as i32
}

struct Rt<'a> {
    asm: &'a mut Assembler,
}

impl<'a> Rt<'a> {
    fn new(asm: &'a mut Assembler) -> Self {
        Self { asm }
    }

    fn prologue(&mut self, frame: u32) {
        self.asm.push_rbp();
        self.asm.mov_rbp_rsp();
        if frame > 0 {
            self.asm.sub_rsp_imm32(frame);
        }
    }

    fn epilogue(&mut self) {
        self.asm.mov_rsp_rbp();
        self.asm.pop_rbp();
        self.asm.ret();
    }

    fn load_arg(&mut self, n: usize, index: usize, dst: Reg) {
        self.asm.mov_r64_mem(dst, Reg::Rbp, arg_off(n, index));
    }

    fn push_arg(&mut self, n: usize, index: usize) {
        self.load_arg(n, index, Reg::Rax);
        self.asm.push(Reg::Rax);
    }

    fn push_label(&mut self, label: &str) {
        self.asm.mov_label_addr(Reg::Rax, label);
        self.asm.push(Reg::Rax);
    }

    fn call(&mut self, label: &str, nargs: usize) {
        self.asm.call_label(label);
        if nargs > 0 {
            self.asm.add_rsp_imm32((nargs * 8) as u32);
        }
    }

    fn print_cstr(&mut self, fd: u32, label: &str) {
        self.asm.mov_r32_imm32(Reg::Rax, fd);
        self.asm.push(Reg::Rax);
        self.push_label(label);
        self.call(WRITE_CSTR, 2);
    }

    fn print_cstr_arg(&mut self, n: usize, index: usize, label: &str) {
        self.load_arg(n, index, Reg::Rax);
        self.asm.push(Reg::Rax);
        self.push_label(label);
        self.call(WRITE_CSTR, 2);
    }

    fn push_fd_slot(&mut self, offset: i32) {
        self.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, offset);
        self.asm.push(Reg::Rax);
    }

    fn print_cstr_slot(&mut self, offset: i32, label: &str) {
        self.push_fd_slot(offset);
        self.push_label(label);
        self.call(WRITE_CSTR, 2);
    }
}

fn data_cstr(asm: &mut Assembler, label: &str, text: &[u8]) {
    asm.bind_data(label);
    asm.data_bytes(text);
    asm.data_u8(0);
}

pub fn emit(asm: &mut Assembler) {
    emit_data(asm);
    emit_write(asm);
    emit_write_cstr(asm);
    emit_object_get_class(asm);
    emit_object_hash_code(asm);
    emit_object_equals(asm);
    emit_array_new(asm);
    emit_array_at(asm);
    emit_write_u64(asm);
    emit_write_i64(asm);
    emit_println_int(asm);
    emit_println_bool(asm);
    emit_println_str(asm);
    emit_print_double(asm);
    emit_println_f64(asm);
    emit_println_f32(asm);
    emit_str_eq(asm);
    emit_alloc(asm);
    emit_frames(asm);
    emit_fatal(asm);
    emit_bad_dispatch(asm);
    emit_runtime_error(asm);
    emit_division(asm, DIV_I32, MOD_I32, false);
    emit_division(asm, DIV_I64, MOD_I64, true);
}

fn emit_data(asm: &mut Assembler) {
    asm.bind_data(ARENA_CUR);
    asm.data_u64(0);
    asm.bind_data(ARENA_END);
    asm.data_u64(0);
    asm.bind_data(FRAME_COUNT);
    asm.data_u64(0);
    asm.bind_data(FRAMES);
    asm.data_zeros(1024 * 16);

    data_cstr(asm, S_NEWLINE, b"\n");
    data_cstr(asm, S_INDENT, b"    at ");
    data_cstr(asm, S_PREFIX, b"runtime error: ");
    data_cstr(asm, S_OPEN, b" (");
    data_cstr(asm, S_COLON, b":");
    data_cstr(asm, S_CLOSE, b")");
    data_cstr(asm, S_MAIN_FRAME, b"    at Class Main (");
    data_cstr(asm, S_TRUE, b"true");
    data_cstr(asm, S_FALSE, b"false");
    data_cstr(asm, S_NAN, b"nan");
    data_cstr(asm, S_INF, b"inf");
    data_cstr(asm, S_DOT, b".");
    data_cstr(asm, S_ZERO, b"0");
    data_cstr(asm, S_MINUS, b"-");
    data_cstr(asm, S_ZERO_DOT, b"0.");
    data_cstr(asm, S_ZEROS, b"000");
    data_cstr(asm, S_E, b"e");
    data_cstr(asm, S_PLUS, b"+");
    data_cstr(
        asm,
        S_BAD_DISPATCH,
        b"runtime error: generic dispatch failed",
    );
    data_cstr(asm, M_DIVZERO, b"division by zero");
    data_cstr(asm, M_STACK, b"call stack overflow");
    data_cstr(asm, M_OOM, b"out of memory");
    data_cstr(asm, M_ARRAY_LENGTH, b"negative array length");
    data_cstr(asm, M_ARRAY_BOUNDS, b"array index out of bounds");
}

fn emit_write(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(WRITE);
    rt.prologue(0);
    rt.load_arg(3, 0, Reg::Rdi);
    rt.load_arg(3, 1, Reg::Rsi);
    rt.load_arg(3, 2, Reg::Rdx);
    rt.asm.mov_r32_imm32(Reg::Rax, 1);
    rt.asm.syscall();
    rt.epilogue();
}

fn emit_write_cstr(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(WRITE_CSTR);
    rt.prologue(0);
    let loop_label = rt.asm.fresh_label("wcstr_loop");
    let done_label = rt.asm.fresh_label("wcstr_done");
    rt.load_arg(2, 1, Reg::Rsi);
    rt.asm.mov_r64_r64(Reg::R8, Reg::Rsi);
    rt.asm.xor_rr(Reg::Rdx, Reg::Rdx);
    rt.asm.bind_code(&loop_label);
    rt.asm.movzx_r32_mem8(Reg::Rax, Reg::Rsi, 0);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::E, &done_label);
    rt.asm.inc_r(Reg::Rsi);
    rt.asm.inc_r(Reg::Rdx);
    rt.asm.jmp_label(&loop_label);
    rt.asm.bind_code(&done_label);
    rt.asm.mov_r64_r64(Reg::Rsi, Reg::R8);
    rt.load_arg(2, 0, Reg::Rdi);
    rt.asm.mov_r32_imm32(Reg::Rax, 1);
    rt.asm.syscall();
    rt.epilogue();
}

fn emit_object_get_class(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(OBJECT_GET_CLASS);
    rt.prologue(0);
    rt.load_arg(1, 0, Reg::Rax);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rax, 0);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rax, -8);
    rt.epilogue();
}

fn emit_object_hash_code(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(OBJECT_HASH_CODE);
    rt.prologue(0);
    rt.load_arg(1, 0, Reg::Rax);
    rt.asm.mov_r64_r64(Reg::Rcx, Reg::Rax);
    rt.asm.shr_r_imm8(Reg::Rcx, 3);
    rt.asm.xor_rr(Reg::Rax, Reg::Rcx);
    rt.asm.mov_r64_r64(Reg::Rcx, Reg::Rax);
    rt.asm.shr_r_imm8(Reg::Rcx, 11);
    rt.asm.xor_rr(Reg::Rax, Reg::Rcx);
    rt.asm.movsxd(Reg::Rax, Reg::Rax);
    rt.epilogue();
}

fn emit_object_equals(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(OBJECT_EQUALS);
    rt.prologue(0);
    rt.load_arg(2, 0, Reg::Rax);
    rt.load_arg(2, 1, Reg::Rcx);
    rt.asm.cmp_rr(Reg::Rax, Reg::Rcx);
    rt.asm.mov_r32_imm32(Reg::Rax, 0);
    rt.asm.setcc(Cond::E, Reg::Rax);
    rt.epilogue();
}

fn emit_array_new(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(ARRAY_NEW);
    rt.prologue(16);
    let ok = rt.asm.fresh_label("an_ok");

    rt.load_arg(4, 0, Reg::Rax);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::Ge, &ok);

    rt.push_label(M_ARRAY_LENGTH);
    rt.push_arg(4, 1);
    rt.push_arg(4, 2);
    rt.push_arg(4, 3);
    rt.call(RUNTIME_ERROR, 4);

    rt.asm.bind_code(&ok);
    rt.asm.mov_mem_r64(Reg::Rbp, -8, Reg::Rax);
    rt.asm.add_imm32(Reg::Rax, 1);
    rt.asm.shl_r_imm8(Reg::Rax, 3);
    rt.asm.push(Reg::Rax);
    rt.call(ALLOC, 1);
    rt.asm.mov_r64_mem(Reg::Rcx, Reg::Rbp, -8);
    rt.asm.mov_mem_r64(Reg::Rax, 0, Reg::Rcx);
    rt.epilogue();
}

fn emit_array_at(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(ARRAY_AT);
    rt.prologue(16);
    let non_negative = rt.asm.fresh_label("aa_non_negative");
    let in_bounds = rt.asm.fresh_label("aa_in_bounds");
    let error = rt.asm.fresh_label("aa_error");

    rt.load_arg(5, 0, Reg::Rax);
    rt.asm.mov_mem_r64(Reg::Rbp, -8, Reg::Rax);
    rt.load_arg(5, 1, Reg::Rcx);
    rt.asm.mov_mem_r64(Reg::Rbp, -16, Reg::Rcx);
    rt.asm.test_rr(Reg::Rcx, Reg::Rcx);
    rt.asm.jcc_label(Cond::Ge, &non_negative);
    rt.asm.jmp_label(&error);

    rt.asm.bind_code(&non_negative);
    rt.load_arg(5, 0, Reg::Rax);
    rt.asm.mov_r64_mem(Reg::Rdx, Reg::Rax, 0);
    rt.asm.cmp_rr(Reg::Rcx, Reg::Rdx);
    rt.asm.jcc_label(Cond::L, &in_bounds);

    rt.asm.bind_code(&error);
    rt.push_label(M_ARRAY_BOUNDS);
    rt.push_arg(5, 2);
    rt.push_arg(5, 3);
    rt.push_arg(5, 4);
    rt.call(RUNTIME_ERROR, 4);

    rt.asm.bind_code(&in_bounds);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -8);
    rt.asm.mov_r64_mem(Reg::Rcx, Reg::Rbp, -16);
    rt.asm.shl_r_imm8(Reg::Rcx, 3);
    rt.asm.add_rr(Reg::Rax, Reg::Rcx);
    rt.asm.add_imm32(Reg::Rax, 8);
    rt.epilogue();
}

fn emit_write_u64(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(WRITE_U64);
    rt.prologue(32);
    let loop_label = rt.asm.fresh_label("wu64_loop");
    rt.load_arg(2, 1, Reg::Rax);
    rt.asm.mov_r32_imm32(Reg::Rcx, 10);
    rt.asm.lea(Reg::R8, Reg::Rbp, -32);
    rt.asm.xor_rr(Reg::R9, Reg::R9);
    rt.asm.bind_code(&loop_label);
    rt.asm.xor_rr(Reg::Rdx, Reg::Rdx);
    rt.asm.div_r64(Reg::Rcx);
    rt.asm.add_imm32(Reg::Rdx, b'0' as i32);
    rt.asm.dec_r(Reg::R8);
    rt.asm.mov8_mem_r8(Reg::R8, 0, Reg::Rdx);
    rt.asm.inc_r(Reg::R9);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::Ne, &loop_label);
    rt.asm.mov_r64_r64(Reg::Rsi, Reg::R8);
    rt.asm.mov_r64_r64(Reg::Rdx, Reg::R9);
    rt.load_arg(2, 0, Reg::Rdi);
    rt.asm.mov_r32_imm32(Reg::Rax, 1);
    rt.asm.syscall();
    rt.epilogue();
}

fn emit_write_i64(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(WRITE_I64);
    rt.prologue(0);
    let positive = rt.asm.fresh_label("wi64_positive");
    let have_value = rt.asm.fresh_label("wi64_have_value");
    rt.load_arg(2, 1, Reg::Rax);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::Ge, &positive);

    rt.print_cstr_arg(2, 0, S_MINUS);
    rt.load_arg(2, 1, Reg::R8);
    rt.asm.neg_r(Reg::R8);
    rt.asm.jmp_label(&have_value);

    rt.asm.bind_code(&positive);
    rt.load_arg(2, 1, Reg::R8);

    rt.asm.bind_code(&have_value);
    rt.load_arg(2, 0, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.asm.push(Reg::R8);
    rt.call(WRITE_U64, 2);
    rt.epilogue();
}

fn emit_println_int(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(PRINTLN_INT);
    rt.prologue(0);
    rt.load_arg(2, 0, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.load_arg(2, 1, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_I64, 2);
    rt.print_cstr_arg(2, 0, S_NEWLINE);
    rt.epilogue();
}

fn emit_println_bool(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(PRINTLN_BOOL);
    rt.prologue(0);
    let false_label = rt.asm.fresh_label("pb_false");
    let have_label = rt.asm.fresh_label("pb_have");
    rt.load_arg(2, 1, Reg::Rax);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::E, &false_label);
    rt.asm.mov_label_addr(Reg::R8, S_TRUE);
    rt.asm.jmp_label(&have_label);
    rt.asm.bind_code(&false_label);
    rt.asm.mov_label_addr(Reg::R8, S_FALSE);
    rt.asm.bind_code(&have_label);
    rt.load_arg(2, 0, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.asm.push(Reg::R8);
    rt.call(WRITE_CSTR, 2);
    rt.print_cstr_arg(2, 0, S_NEWLINE);
    rt.epilogue();
}

fn emit_println_str(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(PRINTLN_STR);
    rt.prologue(0);
    rt.load_arg(2, 0, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.load_arg(2, 1, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_CSTR, 2);
    rt.print_cstr_arg(2, 0, S_NEWLINE);
    rt.epilogue();
}

fn emit_print_double(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(PRINT_DOUBLE);
    rt.prologue(96);

    let nonneg = rt.asm.fresh_label("pd_nonneg");
    let have_abs = rt.asm.fresh_label("pd_have_abs");
    let nonzero = rt.asm.fresh_label("pd_nonzero");
    let finite = rt.asm.fresh_label("pd_finite");
    let is_inf = rt.asm.fresh_label("pd_inf");
    let done = rt.asm.fresh_label("pd_done");

    rt.load_arg(2, 0, Reg::Rax);
    rt.asm.mov_mem_r64(Reg::Rbp, -40, Reg::Rax);
    rt.load_arg(2, 1, Reg::Rax);
    rt.asm.mov_r64_r64(Reg::Rcx, Reg::Rax);
    rt.asm.shr_r_imm8(Reg::Rcx, 63);
    rt.asm.test_rr(Reg::Rcx, Reg::Rcx);
    rt.asm.jcc_label(Cond::E, &nonneg);

    rt.print_cstr_slot(-40, S_MINUS);
    rt.load_arg(2, 1, Reg::Rax);
    rt.asm.mov_r64_imm64(Reg::Rcx, 0x7fff_ffff_ffff_ffff);
    rt.asm.and_rr(Reg::Rax, Reg::Rcx);
    rt.asm.jmp_label(&have_abs);

    rt.asm.bind_code(&nonneg);
    rt.asm.bind_code(&have_abs);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::Ne, &nonzero);
    rt.print_cstr_slot(-40, S_ZERO);
    rt.asm.jmp_label(&done);

    rt.asm.bind_code(&nonzero);
    rt.asm.mov_r64_r64(Reg::Rcx, Reg::Rax);
    rt.asm.shr_r_imm8(Reg::Rcx, 52);
    rt.asm.and_imm32(Reg::Rcx, 0x7ff);
    rt.asm.mov_r32_imm32(Reg::Rdx, 0x7ff);
    rt.asm.cmp_rr(Reg::Rcx, Reg::Rdx);
    rt.asm.jcc_label(Cond::Ne, &finite);

    // Inf or NaN: inspect the mantissa.
    rt.asm.mov_r64_imm64(Reg::Rcx, 0x000f_ffff_ffff_ffff);
    rt.asm.mov_r64_r64(Reg::Rdx, Reg::Rax);
    rt.asm.and_rr(Reg::Rdx, Reg::Rcx);
    rt.asm.test_rr(Reg::Rdx, Reg::Rdx);
    rt.asm.jcc_label(Cond::E, &is_inf);
    rt.print_cstr_slot(-40, S_NAN);
    rt.asm.jmp_label(&done);
    rt.asm.bind_code(&is_inf);
    rt.print_cstr_slot(-40, S_INF);
    rt.asm.jmp_label(&done);

    // Format finite nonzero values like printf("%g", value) with precision 6.
    rt.asm.bind_code(&finite);
    rt.asm.movq_xmm_r64(Xmm::Xmm0, Reg::Rax);

    rt.asm.mov_r64_imm64(Reg::Rax, 10.0_f64.to_bits());
    rt.asm.movq_xmm_r64(Xmm::Xmm3, Reg::Rax);
    rt.asm.mov_r64_imm64(Reg::Rax, 1.0_f64.to_bits());
    rt.asm.movq_xmm_r64(Xmm::Xmm4, Reg::Rax);
    rt.asm.mov_r64_imm64(Reg::Rax, 100_000.0_f64.to_bits());
    rt.asm.movq_xmm_r64(Xmm::Xmm5, Reg::Rax);
    rt.asm.mov_r64_imm64(Reg::Rax, 0.5_f64.to_bits());
    rt.asm.movq_xmm_r64(Xmm::Xmm2, Reg::Rax);

    // Bring the magnitude into [1, 10) and track the decimal exponent.
    rt.asm.xor_rr(Reg::R8, Reg::R8);
    let up_loop = rt.asm.fresh_label("pd_up");
    let up_done = rt.asm.fresh_label("pd_up_done");
    let down_loop = rt.asm.fresh_label("pd_down");
    let down_done = rt.asm.fresh_label("pd_down_done");
    rt.asm.bind_code(&up_loop);
    rt.asm.ucomisd(Xmm::Xmm0, Xmm::Xmm3);
    rt.asm.jcc_label(Cond::B, &up_done);
    rt.asm.divsd(Xmm::Xmm0, Xmm::Xmm3);
    rt.asm.inc_r(Reg::R8);
    rt.asm.jmp_label(&up_loop);
    rt.asm.bind_code(&up_done);
    rt.asm.bind_code(&down_loop);
    rt.asm.ucomisd(Xmm::Xmm0, Xmm::Xmm4);
    rt.asm.jcc_label(Cond::Ae, &down_done);
    rt.asm.mulsd(Xmm::Xmm0, Xmm::Xmm3);
    rt.asm.dec_r(Reg::R8);
    rt.asm.jmp_label(&down_loop);
    rt.asm.bind_code(&down_done);

    // Round to six significant digits.
    rt.asm.mulsd(Xmm::Xmm0, Xmm::Xmm5);
    rt.asm.addsd(Xmm::Xmm0, Xmm::Xmm2);
    rt.asm.cvttsd2si(Reg::Rax, Xmm::Xmm0);
    let no_carry = rt.asm.fresh_label("pd_no_carry");
    rt.asm.mov_r64_imm64(Reg::Rcx, 1_000_000);
    rt.asm.cmp_rr(Reg::Rax, Reg::Rcx);
    rt.asm.jcc_label(Cond::Ne, &no_carry);
    rt.asm.mov_r32_imm32(Reg::Rax, 100_000);
    rt.asm.inc_r(Reg::R8);
    rt.asm.bind_code(&no_carry);
    rt.asm.mov_mem_r64(Reg::Rbp, -8, Reg::R8);

    // Render the six digits into a fixed-size buffer at [rbp-96].
    rt.asm.lea(Reg::Rdi, Reg::Rbp, -96);
    rt.asm.mov_r64_r64(Reg::Rsi, Reg::Rdi);
    rt.asm.add_imm32(Reg::Rsi, 6);
    rt.asm.mov_r32_imm32(Reg::R9, 6);
    rt.asm.mov_r32_imm32(Reg::Rcx, 10);
    let digit_loop = rt.asm.fresh_label("pd_digits");
    rt.asm.bind_code(&digit_loop);
    rt.asm.xor_rr(Reg::Rdx, Reg::Rdx);
    rt.asm.div_r64(Reg::Rcx);
    rt.asm.add_imm32(Reg::Rdx, b'0' as i32);
    rt.asm.dec_r(Reg::Rsi);
    rt.asm.mov8_mem_r8(Reg::Rsi, 0, Reg::Rdx);
    rt.asm.dec_r(Reg::R9);
    rt.asm.jcc_label(Cond::Ne, &digit_loop);
    rt.asm.mov_mem_r64(Reg::Rbp, -24, Reg::Rsi);

    // Find the last significant digit so trailing zeros can be stripped.
    rt.asm.mov_r64_r64(Reg::R8, Reg::Rsi);
    rt.asm.add_imm32(Reg::R8, 5);
    rt.asm.mov_r32_imm32(Reg::R9, 5);
    let scan_loop = rt.asm.fresh_label("pd_scan");
    let scan_found = rt.asm.fresh_label("pd_scan_found");
    rt.asm.bind_code(&scan_loop);
    rt.asm.mov_r8_mem8(Reg::Rax, Reg::R8, 0);
    rt.asm.movzx_r32_r8(Reg::Rax, Reg::Rax);
    rt.asm.mov_r32_imm32(Reg::Rcx, b'0' as u32);
    rt.asm.cmp_rr(Reg::Rax, Reg::Rcx);
    rt.asm.jcc_label(Cond::Ne, &scan_found);
    rt.asm.dec_r(Reg::R8);
    rt.asm.dec_r(Reg::R9);
    rt.asm.jmp_label(&scan_loop);
    rt.asm.bind_code(&scan_found);
    rt.asm.mov_mem_r64(Reg::Rbp, -16, Reg::R9);

    // %g uses scientific notation when the decimal exponent is < -4 or >= 6.
    let scientific = rt.asm.fresh_label("pd_scientific");
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -8);
    rt.asm.mov_r64_imm64(Reg::Rcx, (-4i64) as u64);
    rt.asm.cmp_rr(Reg::Rax, Reg::Rcx);
    rt.asm.jcc_label(Cond::L, &scientific);
    rt.asm.mov_r32_imm32(Reg::Rcx, 6);
    rt.asm.cmp_rr(Reg::Rax, Reg::Rcx);
    rt.asm.jcc_label(Cond::Ge, &scientific);

    // Fixed-point formatting.
    let fixed_neg = rt.asm.fresh_label("pd_fixed_neg");
    let fixed_done = rt.asm.fresh_label("pd_fixed_done");
    let skip_zeros = rt.asm.fresh_label("pd_skip_zeros");
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -8);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::L, &fixed_neg);

    // e >= 0: print the integer digits, then a trimmed fraction if present.
    rt.asm.mov_r64_mem(Reg::R9, Reg::Rbp, -8);
    rt.asm.add_imm32(Reg::R9, 1);
    rt.asm.mov_r64_mem(Reg::R8, Reg::Rbp, -24);
    rt.push_fd_slot(-40);
    rt.asm.push(Reg::R8);
    rt.asm.push(Reg::R9);
    rt.call(WRITE, 3);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -16);
    rt.asm.mov_r64_mem(Reg::Rcx, Reg::Rbp, -8);
    rt.asm.add_imm32(Reg::Rcx, 1);
    rt.asm.cmp_rr(Reg::Rax, Reg::Rcx);
    rt.asm.jcc_label(Cond::L, &fixed_done);
    rt.print_cstr_slot(-40, S_DOT);
    rt.asm.mov_r64_mem(Reg::R8, Reg::Rbp, -24);
    rt.asm.mov_r64_mem(Reg::Rcx, Reg::Rbp, -8);
    rt.asm.add_imm32(Reg::Rcx, 1);
    rt.asm.add_rr(Reg::R8, Reg::Rcx);
    rt.asm.mov_r64_mem(Reg::R9, Reg::Rbp, -16);
    rt.asm.sub_rr(Reg::R9, Reg::Rcx);
    rt.asm.add_imm32(Reg::R9, 1);
    rt.push_fd_slot(-40);
    rt.asm.push(Reg::R8);
    rt.asm.push(Reg::R9);
    rt.call(WRITE, 3);
    rt.asm.jmp_label(&fixed_done);

    // e < 0: "0." followed by -e-1 zeros and the significant digits.
    rt.asm.bind_code(&fixed_neg);
    rt.print_cstr_slot(-40, S_ZERO_DOT);
    rt.asm.mov_r64_mem(Reg::R9, Reg::Rbp, -8);
    rt.asm.neg_r(Reg::R9);
    rt.asm.sub_imm32(Reg::R9, 1);
    rt.asm.test_rr(Reg::R9, Reg::R9);
    rt.asm.jcc_label(Cond::E, &skip_zeros);
    rt.asm.mov_label_addr(Reg::R8, S_ZEROS);
    rt.push_fd_slot(-40);
    rt.asm.push(Reg::R8);
    rt.asm.push(Reg::R9);
    rt.call(WRITE, 3);
    rt.asm.bind_code(&skip_zeros);
    rt.asm.mov_r64_mem(Reg::R9, Reg::Rbp, -16);
    rt.asm.add_imm32(Reg::R9, 1);
    rt.asm.mov_r64_mem(Reg::R8, Reg::Rbp, -24);
    rt.push_fd_slot(-40);
    rt.asm.push(Reg::R8);
    rt.asm.push(Reg::R9);
    rt.call(WRITE, 3);
    rt.asm.bind_code(&fixed_done);
    rt.asm.jmp_label(&done);

    // Scientific formatting: d[.fffff]e±XX.
    rt.asm.bind_code(&scientific);
    rt.asm.mov_r64_mem(Reg::R8, Reg::Rbp, -24);
    rt.asm.mov_r32_imm32(Reg::R9, 1);
    rt.push_fd_slot(-40);
    rt.asm.push(Reg::R8);
    rt.asm.push(Reg::R9);
    rt.call(WRITE, 3);
    let sci_no_frac = rt.asm.fresh_label("pd_sci_no_frac");
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -16);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::E, &sci_no_frac);
    rt.print_cstr_slot(-40, S_DOT);
    rt.asm.mov_r64_mem(Reg::R8, Reg::Rbp, -24);
    rt.asm.add_imm32(Reg::R8, 1);
    rt.asm.mov_r64_mem(Reg::R9, Reg::Rbp, -16);
    rt.push_fd_slot(-40);
    rt.asm.push(Reg::R8);
    rt.asm.push(Reg::R9);
    rt.call(WRITE, 3);
    rt.asm.bind_code(&sci_no_frac);
    rt.print_cstr_slot(-40, S_E);
    let sci_neg = rt.asm.fresh_label("pd_sci_neg");
    let sci_exp = rt.asm.fresh_label("pd_sci_exp");
    let sci_exp_int = rt.asm.fresh_label("pd_sci_exp_int");
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -8);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::L, &sci_neg);
    rt.print_cstr_slot(-40, S_PLUS);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -8);
    rt.asm.mov_mem_r64(Reg::Rbp, -32, Reg::Rax);
    rt.asm.jmp_label(&sci_exp);
    rt.asm.bind_code(&sci_neg);
    rt.print_cstr_slot(-40, S_MINUS);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -8);
    rt.asm.neg_r(Reg::Rax);
    rt.asm.mov_mem_r64(Reg::Rbp, -32, Reg::Rax);
    rt.asm.bind_code(&sci_exp);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -32);
    rt.asm.mov_r32_imm32(Reg::Rcx, 10);
    rt.asm.cmp_rr(Reg::Rax, Reg::Rcx);
    rt.asm.jcc_label(Cond::Ge, &sci_exp_int);
    rt.print_cstr_slot(-40, S_ZERO);
    rt.push_fd_slot(-40);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -32);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_U64, 2);
    rt.asm.jmp_label(&done);
    rt.asm.bind_code(&sci_exp_int);
    rt.push_fd_slot(-40);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -32);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_U64, 2);

    rt.asm.bind_code(&done);
    rt.epilogue();
}

fn emit_println_f64(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(PRINTLN_F64);
    rt.prologue(0);
    rt.load_arg(2, 0, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.load_arg(2, 1, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(PRINT_DOUBLE, 2);
    rt.print_cstr_arg(2, 0, S_NEWLINE);
    rt.epilogue();
}

fn emit_println_f32(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(PRINTLN_F32);
    rt.prologue(0);
    rt.load_arg(2, 0, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.load_arg(2, 1, Reg::Rax);
    rt.asm.movd_xmm_r32(Xmm::Xmm0, Reg::Rax);
    rt.asm.cvtss2sd(Xmm::Xmm0, Xmm::Xmm0);
    rt.asm.movq_r64_xmm(Reg::Rax, Xmm::Xmm0);
    rt.asm.push(Reg::Rax);
    rt.call(PRINT_DOUBLE, 2);
    rt.print_cstr_arg(2, 0, S_NEWLINE);
    rt.epilogue();
}

fn emit_str_eq(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(STR_EQ);
    rt.prologue(0);
    let loop_label = rt.asm.fresh_label("seq_loop");
    let true_label = rt.asm.fresh_label("seq_true");
    let false_label = rt.asm.fresh_label("seq_false");
    rt.load_arg(2, 0, Reg::Rsi);
    rt.load_arg(2, 1, Reg::Rdi);
    rt.asm.bind_code(&loop_label);
    rt.asm.movzx_r32_mem8(Reg::Rax, Reg::Rsi, 0);
    rt.asm.movzx_r32_mem8(Reg::Rcx, Reg::Rdi, 0);
    rt.asm.cmp_rr(Reg::Rax, Reg::Rcx);
    rt.asm.jcc_label(Cond::Ne, &false_label);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::E, &true_label);
    rt.asm.inc_r(Reg::Rsi);
    rt.asm.inc_r(Reg::Rdi);
    rt.asm.jmp_label(&loop_label);
    rt.asm.bind_code(&true_label);
    rt.asm.mov_r32_imm32(Reg::Rax, 1);
    rt.epilogue();
    rt.asm.bind_code(&false_label);
    rt.asm.mov_r32_imm32(Reg::Rax, 0);
    rt.epilogue();
}

fn emit_alloc(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(ALLOC);
    rt.prologue(16);
    let bump = rt.asm.fresh_label("alloc_bump");
    let mmap = rt.asm.fresh_label("alloc_mmap");
    let size_ok = rt.asm.fresh_label("alloc_size_ok");
    let oom = rt.asm.fresh_label("alloc_oom");
    let done = rt.asm.fresh_label("alloc_done");

    rt.load_arg(1, 0, Reg::R8);
    rt.asm.add_imm32(Reg::R8, 7);
    rt.asm.and_imm32(Reg::R8, -8);
    rt.asm.mov_mem_r64(Reg::Rbp, -8, Reg::R8);

    rt.asm.mov_label_addr(Reg::Rcx, ARENA_CUR);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rcx, 0);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::E, &mmap);
    rt.asm.mov_label_addr(Reg::Rcx, ARENA_END);
    rt.asm.mov_r64_mem(Reg::Rdx, Reg::Rcx, 0);
    rt.asm.mov_r64_r64(Reg::R9, Reg::Rax);
    rt.asm.add_rr(Reg::R9, Reg::R8);
    rt.asm.cmp_rr(Reg::R9, Reg::Rdx);
    rt.asm.jcc_label(Cond::Be, &bump);
    rt.asm.jmp_label(&mmap);

    rt.asm.bind_code(&bump);
    rt.asm.mov_label_addr(Reg::Rcx, ARENA_CUR);
    rt.asm.mov_mem_r64(Reg::Rcx, 0, Reg::R9);
    rt.asm.jmp_label(&done);

    rt.asm.bind_code(&mmap);
    rt.asm.mov_r64_mem(Reg::R9, Reg::Rbp, -8);
    rt.asm.mov_r32_imm32(Reg::R8, 65536);
    rt.asm.cmp_rr(Reg::R9, Reg::R8);
    rt.asm.jcc_label(Cond::A, &size_ok);
    rt.asm.mov_r64_r64(Reg::R9, Reg::R8);
    rt.asm.bind_code(&size_ok);
    rt.asm.add_imm32(Reg::R9, 4095);
    rt.asm.and_imm32(Reg::R9, -4096);
    rt.asm.mov_mem_r64(Reg::Rbp, -16, Reg::R9);

    rt.asm.mov_r32_imm32(Reg::Rax, 9);
    rt.asm.xor_rr(Reg::Rdi, Reg::Rdi);
    rt.asm.mov_r64_r64(Reg::Rsi, Reg::R9);
    rt.asm.mov_r32_imm32(Reg::Rdx, 3);
    rt.asm.mov_r32_imm32(Reg::R10, 0x22);
    rt.asm.mov_r64_imm64(Reg::R8, u64::MAX);
    rt.asm.xor_rr(Reg::R9, Reg::R9);
    rt.asm.syscall();
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::L, &oom);

    rt.asm.mov_r64_mem(Reg::R8, Reg::Rbp, -8);
    rt.asm.mov_r64_mem(Reg::R9, Reg::Rbp, -16);
    rt.asm.mov_r64_r64(Reg::Rdx, Reg::Rax);
    rt.asm.add_rr(Reg::Rdx, Reg::R8);
    rt.asm.mov_label_addr(Reg::Rcx, ARENA_CUR);
    rt.asm.mov_mem_r64(Reg::Rcx, 0, Reg::Rdx);
    rt.asm.mov_r64_r64(Reg::Rdx, Reg::Rax);
    rt.asm.add_rr(Reg::Rdx, Reg::R9);
    rt.asm.mov_label_addr(Reg::Rcx, ARENA_END);
    rt.asm.mov_mem_r64(Reg::Rcx, 0, Reg::Rdx);
    rt.asm.jmp_label(&done);

    rt.asm.bind_code(&oom);
    rt.push_label(M_OOM);
    rt.call(FATAL, 1);

    rt.asm.bind_code(&done);
    rt.epilogue();
}

fn emit_frames(asm: &mut Assembler) {
    {
        let mut rt = Rt::new(asm);
        rt.asm.bind_code(PUSH_FRAME);
        rt.prologue(0);
        let overflow = rt.asm.fresh_label("pf_overflow");
        let done = rt.asm.fresh_label("pf_done");
        rt.asm.mov_label_addr(Reg::Rcx, FRAME_COUNT);
        rt.asm.mov_r64_mem(Reg::Rax, Reg::Rcx, 0);
        rt.asm.mov_r32_imm32(Reg::Rdx, 1024);
        rt.asm.cmp_rr(Reg::Rax, Reg::Rdx);
        rt.asm.jcc_label(Cond::Ge, &overflow);
        rt.asm.mov_r64_r64(Reg::R9, Reg::Rax);
        rt.asm.shl_r_imm8(Reg::R9, 4);
        rt.asm.mov_label_addr(Reg::Rcx, FRAMES);
        rt.asm.add_rr(Reg::Rcx, Reg::R9);
        rt.load_arg(2, 0, Reg::Rdx);
        rt.asm.mov_mem_r64(Reg::Rcx, 0, Reg::Rdx);
        rt.load_arg(2, 1, Reg::Rdx);
        rt.asm.mov_mem_r64(Reg::Rcx, 8, Reg::Rdx);
        rt.asm.inc_r(Reg::Rax);
        rt.asm.mov_label_addr(Reg::Rcx, FRAME_COUNT);
        rt.asm.mov_mem_r64(Reg::Rcx, 0, Reg::Rax);
        rt.asm.jmp_label(&done);
        rt.asm.bind_code(&overflow);
        rt.push_label(M_STACK);
        rt.call(FATAL, 1);
        rt.asm.bind_code(&done);
        rt.epilogue();
    }

    {
        let mut rt = Rt::new(asm);
        rt.asm.bind_code(POP_FRAME);
        rt.prologue(0);
        let done = rt.asm.fresh_label("pop_done");
        rt.asm.mov_label_addr(Reg::Rcx, FRAME_COUNT);
        rt.asm.mov_r64_mem(Reg::Rax, Reg::Rcx, 0);
        rt.asm.test_rr(Reg::Rax, Reg::Rax);
        rt.asm.jcc_label(Cond::E, &done);
        rt.asm.dec_r(Reg::Rax);
        rt.asm.mov_mem_r64(Reg::Rcx, 0, Reg::Rax);
        rt.asm.bind_code(&done);
        rt.epilogue();
    }
}

fn emit_fatal(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(FATAL);
    rt.prologue(0);
    rt.print_cstr(2, S_PREFIX);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.load_arg(1, 0, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_CSTR, 2);
    rt.print_cstr(2, S_NEWLINE);
    rt.asm.mov_r32_imm32(Reg::Rax, 60);
    rt.asm.mov_r32_imm32(Reg::Rdi, 1);
    rt.asm.syscall();
    rt.epilogue();
}

fn emit_bad_dispatch(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(BAD_DISPATCH);
    rt.prologue(0);
    rt.print_cstr(2, S_BAD_DISPATCH);
    rt.print_cstr(2, S_NEWLINE);
    rt.asm.mov_r32_imm32(Reg::Rax, 60);
    rt.asm.mov_r32_imm32(Reg::Rdi, 1);
    rt.asm.syscall();
    rt.epilogue();
}

fn emit_runtime_error(asm: &mut Assembler) {
    let mut rt = Rt::new(asm);
    rt.asm.bind_code(RUNTIME_ERROR);
    rt.prologue(48);

    let no_frames = rt.asm.fresh_label("re_no_frames");
    let top_done = rt.asm.fresh_label("re_top_done");
    let outer_loop = rt.asm.fresh_label("re_outer_loop");
    let outer_done = rt.asm.fresh_label("re_outer_done");
    let exit_label = rt.asm.fresh_label("re_exit");

    rt.print_cstr(2, S_PREFIX);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.load_arg(4, 0, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_CSTR, 2);
    rt.print_cstr(2, S_NEWLINE);

    // Store frame count.
    rt.asm.mov_label_addr(Reg::Rcx, FRAME_COUNT);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rcx, 0);
    rt.asm.mov_mem_r64(Reg::Rbp, -8, Reg::Rax);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::E, &no_frames);

    // Top frame: index = count - 1.
    rt.asm.dec_r(Reg::Rax);
    rt.asm.mov_mem_r64(Reg::Rbp, -16, Reg::Rax);
    rt.asm.mov_r64_r64(Reg::R9, Reg::Rax);
    rt.asm.shl_r_imm8(Reg::R9, 4);
    rt.asm.mov_label_addr(Reg::Rcx, FRAMES);
    rt.asm.add_rr(Reg::Rcx, Reg::R9);
    rt.asm.mov_r64_mem(Reg::Rdx, Reg::Rcx, 0);
    rt.asm.mov_mem_r64(Reg::Rbp, -24, Reg::Rdx);
    rt.asm.mov_r64_mem(Reg::Rdx, Reg::Rcx, 8);
    rt.asm.mov_mem_r64(Reg::Rbp, -32, Reg::Rdx);

    rt.print_cstr(2, S_INDENT);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -24);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_CSTR, 2);
    rt.print_cstr(2, S_OPEN);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.load_arg(4, 1, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_CSTR, 2);
    rt.print_cstr(2, S_COLON);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.load_arg(4, 2, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_U64, 2);
    rt.print_cstr(2, S_COLON);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.load_arg(4, 3, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_U64, 2);
    rt.print_cstr(2, S_CLOSE);
    rt.print_cstr(2, S_NEWLINE);
    rt.asm.jmp_label(&top_done);

    rt.asm.bind_code(&no_frames);
    rt.print_cstr(2, S_MAIN_FRAME);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.load_arg(4, 1, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_CSTR, 2);
    rt.print_cstr(2, S_COLON);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.load_arg(4, 2, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_U64, 2);
    rt.print_cstr(2, S_COLON);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.load_arg(4, 3, Reg::Rax);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_U64, 2);
    rt.print_cstr(2, S_CLOSE);
    rt.print_cstr(2, S_NEWLINE);
    rt.asm.jmp_label(&exit_label);

    // Outer frames: index = count - 2 down to 0.
    rt.asm.bind_code(&top_done);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -8);
    rt.asm.sub_imm32(Reg::Rax, 2);
    rt.asm.mov_mem_r64(Reg::Rbp, -16, Reg::Rax);
    rt.asm.bind_code(&outer_loop);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -16);
    rt.asm.test_rr(Reg::Rax, Reg::Rax);
    rt.asm.jcc_label(Cond::L, &outer_done);
    rt.asm.mov_r64_r64(Reg::R9, Reg::Rax);
    rt.asm.shl_r_imm8(Reg::R9, 4);
    rt.asm.mov_label_addr(Reg::Rcx, FRAMES);
    rt.asm.add_rr(Reg::Rcx, Reg::R9);
    rt.asm.mov_r64_mem(Reg::Rdx, Reg::Rcx, 0);
    rt.asm.mov_mem_r64(Reg::Rbp, -24, Reg::Rdx);
    rt.asm.mov_r64_mem(Reg::Rdx, Reg::Rcx, 8);
    rt.asm.mov_mem_r64(Reg::Rbp, -32, Reg::Rdx);

    rt.print_cstr(2, S_INDENT);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -24);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_CSTR, 2);
    rt.print_cstr(2, S_OPEN);
    rt.asm.mov_r32_imm32(Reg::Rax, 2);
    rt.asm.push(Reg::Rax);
    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -32);
    rt.asm.push(Reg::Rax);
    rt.call(WRITE_CSTR, 2);
    rt.print_cstr(2, S_CLOSE);
    rt.print_cstr(2, S_NEWLINE);

    rt.asm.mov_r64_mem(Reg::Rax, Reg::Rbp, -16);
    rt.asm.dec_r(Reg::Rax);
    rt.asm.mov_mem_r64(Reg::Rbp, -16, Reg::Rax);
    rt.asm.jmp_label(&outer_loop);

    rt.asm.bind_code(&outer_done);
    rt.asm.bind_code(&exit_label);
    rt.asm.mov_r32_imm32(Reg::Rax, 60);
    rt.asm.mov_r32_imm32(Reg::Rdi, 1);
    rt.asm.syscall();
    rt.epilogue();
}

fn emit_division(asm: &mut Assembler, div_label: &str, mod_label: &str, is_long: bool) {
    for (label, is_mod) in [(div_label, false), (mod_label, true)] {
        let mut rt = Rt::new(asm);
        rt.asm.bind_code(label);
        rt.prologue(0);
        let normal = rt.asm.fresh_label("div_normal");
        let error = rt.asm.fresh_label("div_error");
        let done = rt.asm.fresh_label("div_done");

        // b == 0
        rt.load_arg(5, 1, Reg::Rcx);
        rt.asm.test_rr(Reg::Rcx, Reg::Rcx);
        rt.asm.jcc_label(Cond::E, &error);

        rt.load_arg(5, 0, Reg::Rax);
        if is_long {
            let min = i64::MIN as u64;
            rt.asm.mov_r64_imm64(Reg::Rdx, min);
            rt.asm.cmp_rr(Reg::Rax, Reg::Rdx);
            rt.asm.jcc_label(Cond::Ne, &normal);
            rt.asm.mov_r64_imm64(Reg::Rdx, u64::MAX);
            rt.asm.cmp_rr(Reg::Rcx, Reg::Rdx);
            rt.asm.jcc_label(Cond::Ne, &normal);
            if is_mod {
                rt.asm.xor_rr(Reg::Rax, Reg::Rax);
            } else {
                rt.asm.mov_r64_imm64(Reg::Rax, min);
            }
            rt.asm.jmp_label(&done);
        } else {
            let min = (-2147483648i64) as u64;
            rt.asm.mov_r64_imm64(Reg::Rdx, min);
            rt.asm.cmp_rr(Reg::Rax, Reg::Rdx);
            rt.asm.jcc_label(Cond::Ne, &normal);
            rt.asm.mov_r64_imm64(Reg::Rdx, u64::MAX);
            rt.asm.cmp_rr(Reg::Rcx, Reg::Rdx);
            rt.asm.jcc_label(Cond::Ne, &normal);
            if is_mod {
                rt.asm.xor_rr(Reg::Rax, Reg::Rax);
            } else {
                rt.asm.mov_r64_imm64(Reg::Rax, min);
            }
            rt.asm.jmp_label(&done);
        }

        rt.asm.bind_code(&normal);
        if is_long {
            rt.asm.cqo();
            rt.asm.idiv_r64(Reg::Rcx);
        } else {
            rt.asm.cdq();
            rt.asm.idiv_r32(Reg::Rcx);
        }
        if is_mod {
            if is_long {
                rt.asm.mov_r64_r64(Reg::Rax, Reg::Rdx);
            } else {
                rt.asm.movsxd(Reg::Rax, Reg::Rdx);
            }
        } else if !is_long {
            rt.asm.movsxd(Reg::Rax, Reg::Rax);
        }
        rt.asm.jmp_label(&done);

        rt.asm.bind_code(&error);
        rt.push_label(M_DIVZERO);
        rt.push_arg(5, 2);
        rt.push_arg(5, 3);
        rt.push_arg(5, 4);
        rt.call(RUNTIME_ERROR, 4);

        rt.asm.bind_code(&done);
        rt.epilogue();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::x86::Assembler;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    #[test]
    fn runtime_prints_scalars() {
        let mut asm = Assembler::new();
        emit(&mut asm);

        asm.bind_code(START);
        asm.call_label(MAIN);
        asm.mov_r32_r32(Reg::Rdi, Reg::Rax);
        asm.mov_r32_imm32(Reg::Rax, 60);
        asm.syscall();

        asm.bind_code(MAIN);
        asm.push_rbp();
        asm.mov_rbp_rsp();
        // println_int(1, 42)
        asm.mov_r32_imm32(Reg::Rax, 1);
        asm.push(Reg::Rax);
        asm.mov_r32_imm32(Reg::Rax, 42);
        asm.push(Reg::Rax);
        asm.call_label(PRINTLN_INT);
        asm.add_rsp_imm32(16);
        // println_bool(1, true)
        asm.mov_r32_imm32(Reg::Rax, 1);
        asm.push(Reg::Rax);
        asm.mov_r32_imm32(Reg::Rax, 1);
        asm.push(Reg::Rax);
        asm.call_label(PRINTLN_BOOL);
        asm.add_rsp_imm32(16);
        // println_str(1, "hi")
        asm.mov_r32_imm32(Reg::Rax, 1);
        asm.push(Reg::Rax);
        asm.mov_label_addr(Reg::Rax, "msg");
        asm.push(Reg::Rax);
        asm.call_label(PRINTLN_STR);
        asm.add_rsp_imm32(16);
        asm.xor_rr(Reg::Rax, Reg::Rax);
        asm.mov_rsp_rbp();
        asm.pop_rbp();
        asm.ret();

        asm.bind_data("msg");
        asm.data_bytes(b"hi\0");

        let bytes = asm.finish();
        let path = std::env::temp_dir().join(format!("ketla-rt-test-{}", std::process::id()));
        std::fs::write(&path, bytes).expect("write runtime test ELF");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("make runtime test ELF executable");
        let output = (0..100)
            .find_map(|attempt| match Command::new(&path).output() {
                Ok(output) => Some(output),
                Err(error) if error.raw_os_error() == Some(26) && attempt + 1 < 100 => {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    None
                }
                Err(error) => panic!("run runtime test ELF: {error}"),
            })
            .expect("run runtime test ELF");
        let _ = std::fs::remove_file(&path);
        assert_eq!(String::from_utf8_lossy(&output.stdout), "42\ntrue\nhi\n");
        assert_eq!(output.status.code(), Some(0));
    }
}
