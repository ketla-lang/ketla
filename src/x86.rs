//! Minimal x86-64 assembler and static ELF64 executable writer.
//!
//! The compiler targets freestanding x86-64 Linux: generated programs talk to
//! the kernel directly via `syscall` and do not use libc, `cc`, or `ld`.
//!
//! Only the instructions needed by the Ketla backend are implemented. Memory
//! operands always use a 32-bit displacement, which keeps the encoder simple
//! and avoids special cases for `rbp`/`r13`.

use std::collections::HashMap;

pub const ELF_BASE: u64 = 0x40_0000;
const ELF_HEADER_SIZE: usize = 64;
const PROGRAM_HEADER_SIZE: usize = 56;
const PROGRAM_HEADER_COUNT: usize = 3; // text, data, GNU stack
const CODE_OFFSET: usize = ELF_HEADER_SIZE + PROGRAM_HEADER_SIZE * PROGRAM_HEADER_COUNT;
const PAGE_SIZE: usize = 0x1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reg {
    Rax,
    Rcx,
    Rdx,
    Rbx,
    Rsp,
    Rbp,
    Rsi,
    Rdi,
    R8,
    R9,
    R10,
    R11,
    R12,
    R13,
    R14,
    R15,
}

impl Reg {
    pub fn code(self) -> u8 {
        match self {
            Reg::Rax => 0,
            Reg::Rcx => 1,
            Reg::Rdx => 2,
            Reg::Rbx => 3,
            Reg::Rsp => 4,
            Reg::Rbp => 5,
            Reg::Rsi => 6,
            Reg::Rdi => 7,
            Reg::R8 => 8,
            Reg::R9 => 9,
            Reg::R10 => 10,
            Reg::R11 => 11,
            Reg::R12 => 12,
            Reg::R13 => 13,
            Reg::R14 => 14,
            Reg::R15 => 15,
        }
    }

    fn low(self) -> u8 {
        self.code() & 7
    }

    fn high(self) -> bool {
        self.code() >= 8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Xmm {
    Xmm0,
    Xmm1,
    Xmm2,
    Xmm3,
    Xmm4,
    Xmm5,
    Xmm6,
    Xmm7,
    Xmm8,
    Xmm9,
    Xmm10,
    Xmm11,
    Xmm12,
    Xmm13,
    Xmm14,
    Xmm15,
}

impl Xmm {
    pub fn code(self) -> u8 {
        match self {
            Xmm::Xmm0 => 0,
            Xmm::Xmm1 => 1,
            Xmm::Xmm2 => 2,
            Xmm::Xmm3 => 3,
            Xmm::Xmm4 => 4,
            Xmm::Xmm5 => 5,
            Xmm::Xmm6 => 6,
            Xmm::Xmm7 => 7,
            Xmm::Xmm8 => 8,
            Xmm::Xmm9 => 9,
            Xmm::Xmm10 => 10,
            Xmm::Xmm11 => 11,
            Xmm::Xmm12 => 12,
            Xmm::Xmm13 => 13,
            Xmm::Xmm14 => 14,
            Xmm::Xmm15 => 15,
        }
    }
}

/// Condition codes shared by `setcc` and `jcc`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cond {
    E,
    Ne,
    L,
    Le,
    G,
    Ge,
    B,
    Be,
    A,
    Ae,
    P,
    Np,
}

impl Cond {
    fn code(self) -> u8 {
        match self {
            Cond::E => 0x4,
            Cond::Ne => 0x5,
            Cond::L => 0xc,
            Cond::Le => 0xe,
            Cond::G => 0xf,
            Cond::Ge => 0xd,
            Cond::B => 0x2,
            Cond::Be => 0x6,
            Cond::A => 0x7,
            Cond::Ae => 0x3,
            Cond::P => 0xa,
            Cond::Np => 0xb,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Code,
    Data,
}

#[derive(Clone, Copy, Debug)]
struct Symbol {
    section: Section,
    offset: usize,
}

#[derive(Clone, Copy, Debug)]
enum FixupKind {
    Rel32,
    Abs32,
    Abs64,
}

#[derive(Clone, Debug)]
struct Fixup {
    section: Section,
    offset: usize,
    kind: FixupKind,
    label: String,
}

pub struct Assembler {
    code: Vec<u8>,
    data: Vec<u8>,
    symbols: HashMap<String, Symbol>,
    fixups: Vec<Fixup>,
    next_label: usize,
}

impl Assembler {
    pub fn new() -> Self {
        Self {
            code: Vec::new(),
            data: Vec::new(),
            symbols: HashMap::new(),
            fixups: Vec::new(),
            next_label: 0,
        }
    }

    pub fn code_len(&self) -> usize {
        self.code.len()
    }

    pub fn data_len(&self) -> usize {
        self.data.len()
    }

    pub fn fresh_label(&mut self, prefix: &str) -> String {
        let label = format!(".{prefix}_{}", self.next_label);
        self.next_label += 1;
        label
    }

    pub fn bind_code(&mut self, label: &str) {
        let previous = self
            .symbols
            .insert(label.to_string(), Symbol { section: Section::Code, offset: self.code.len() });
        assert!(previous.is_none(), "duplicate code label `{label}`");
    }

    pub fn bind_data(&mut self, label: &str) {
        let previous = self
            .symbols
            .insert(label.to_string(), Symbol { section: Section::Data, offset: self.data.len() });
        assert!(previous.is_none(), "duplicate data label `{label}`");
    }

    pub fn patch_code_u32(&mut self, offset: usize, value: u32) {
        self.code[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    pub fn emit(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }

    pub fn emit_u8(&mut self, byte: u8) {
        self.code.push(byte);
    }

    pub fn emit_u32(&mut self, value: u32) {
        self.code.extend_from_slice(&value.to_le_bytes());
    }

    pub fn emit_u64(&mut self, value: u64) {
        self.code.extend_from_slice(&value.to_le_bytes());
    }

    fn emit_rel32_fixup(&mut self, label: &str) {
        let offset = self.code.len();
        self.code.extend_from_slice(&[0, 0, 0, 0]);
        self.fixups.push(Fixup {
            section: Section::Code,
            offset,
            kind: FixupKind::Rel32,
            label: label.to_string(),
        });
    }

    fn emit_abs32_fixup(&mut self, label: &str) {
        let offset = self.code.len();
        self.code.extend_from_slice(&[0, 0, 0, 0]);
        self.fixups.push(Fixup {
            section: Section::Code,
            offset,
            kind: FixupKind::Abs32,
            label: label.to_string(),
        });
    }

    // ----- data section -------------------------------------------------

    pub fn data_bytes(&mut self, bytes: &[u8]) {
        self.data.extend_from_slice(bytes);
    }

    pub fn data_u8(&mut self, byte: u8) {
        self.data.push(byte);
    }

    pub fn data_u32(&mut self, value: u32) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    pub fn data_u64(&mut self, value: u64) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    pub fn data_label_ref(&mut self, label: &str) {
        let offset = self.data.len();
        self.data.extend_from_slice(&[0; 8]);
        self.fixups.push(Fixup {
            section: Section::Data,
            offset,
            kind: FixupKind::Abs64,
            label: label.to_string(),
        });
    }

    pub fn data_zeros(&mut self, count: usize) {
        self.data.resize(self.data.len() + count, 0);
    }

    // ----- instruction encoding helpers ---------------------------------

    fn emit_rex(&mut self, w: bool, r: u8, x: u8, b: u8) {
        let value = 0x40 | (u8::from(w) << 3) | (r << 2) | (x << 1) | b;
        if value != 0x40 {
            self.code.push(value);
        }
    }

    fn emit_modrm(&mut self, mod_bits: u8, reg: u8, rm: u8) {
        self.code.push((mod_bits << 6) | ((reg & 7) << 3) | (rm & 7));
    }

    /// `reg` is the ModRM.reg field, `rm` is the ModRM.rm field.
    fn emit_rr(&mut self, opcode: &[u8], reg: Reg, rm: Reg, w: bool) {
        self.emit_rex(w, u8::from(reg.high()), 0, u8::from(rm.high()));
        self.code.extend_from_slice(opcode);
        self.emit_modrm(3, reg.low(), rm.low());
    }

    /// `reg` is the ModRM.reg field; the memory operand uses `base + disp32`.
    fn emit_rm(&mut self, opcode: &[u8], reg: Reg, base: Reg, disp: i32, w: bool) {
        self.emit_rex(w, u8::from(reg.high()), 0, u8::from(base.high()));
        self.code.extend_from_slice(opcode);
        let needs_sib = matches!(base, Reg::Rsp | Reg::R12);
        let rm = if needs_sib { 4 } else { base.low() };
        self.emit_modrm(0b10, reg.low(), rm);
        if needs_sib {
            // scale = 0, index = none (4), base = base.low()
            self.code.push((base.low() & 7) | (4 << 3));
        }
        self.emit_u32(disp as u32);
    }

    /// Same as `emit_rm` but with an 8-bit `reg` field. Used for `setcc` and
    /// byte stores/loads.
    fn emit_rm_reg8(&mut self, opcode: &[u8], reg: Reg, base: Reg, disp: i32) {
        self.emit_rex(false, u8::from(reg.high()), 0, u8::from(base.high()));
        self.code.extend_from_slice(opcode);
        let needs_sib = matches!(base, Reg::Rsp | Reg::R12);
        let rm = if needs_sib { 4 } else { base.low() };
        self.emit_modrm(0b10, reg.low(), rm);
        if needs_sib {
            self.code.push((base.low() & 7) | (4 << 3));
        }
        self.emit_u32(disp as u32);
    }

    fn emit_rr_reg8(&mut self, opcode: &[u8], reg: Reg, rm: Reg) {
        self.emit_rex(false, u8::from(reg.high()), 0, u8::from(rm.high()));
        self.code.extend_from_slice(opcode);
        self.emit_modrm(3, reg.low(), rm.low());
    }

    fn emit_sse_rr(&mut self, prefix: &[u8], opcode: &[u8], reg: u8, rm: u8, w: bool) {
        self.code.extend_from_slice(prefix);
        self.emit_rex(w, reg >> 3, 0, rm >> 3);
        self.code.extend_from_slice(opcode);
        self.emit_modrm(3, reg & 7, rm & 7);
    }

    fn emit_unary(&mut self, opcode: u8, extension: u8, reg: Reg, w: bool) {
        self.emit_rex(w, 0, 0, u8::from(reg.high()));
        self.code.push(opcode);
        self.emit_modrm(3, extension, reg.low());
    }

    // ----- moves --------------------------------------------------------

    pub fn mov_r64_imm64(&mut self, dst: Reg, value: u64) {
        let rex = 0x48 | u8::from(dst.high());
        self.code.push(rex);
        self.code.push(0xb8 + dst.low());
        self.emit_u64(value);
    }

    pub fn mov_r32_imm32(&mut self, dst: Reg, value: u32) {
        if dst.high() {
            self.code.push(0x41);
        }
        self.code.push(0xb8 + dst.low());
        self.emit_u32(value);
    }

    /// Load the absolute 32-bit address of a data or code label into a register.
    /// The instruction is `mov r32, imm32`, which zero-extends to 64 bits.
    pub fn mov_label_addr(&mut self, dst: Reg, label: &str) {
        if dst.high() {
            self.code.push(0x41);
        }
        self.code.push(0xb8 + dst.low());
        self.emit_abs32_fixup(label);
    }

    /// `mov r/m64, r64`; destination is the register.
    pub fn mov_r64_r64(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x89], src, dst, true);
    }

    pub fn mov_r32_r32(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x89], src, dst, false);
    }

    pub fn mov_r64_mem(&mut self, dst: Reg, base: Reg, disp: i32) {
        self.emit_rm(&[0x8b], dst, base, disp, true);
    }

    pub fn mov_mem_r64(&mut self, base: Reg, disp: i32, src: Reg) {
        self.emit_rm(&[0x89], src, base, disp, true);
    }

    pub fn mov_r32_mem(&mut self, dst: Reg, base: Reg, disp: i32) {
        self.emit_rm(&[0x8b], dst, base, disp, false);
    }

    pub fn mov_mem_r32(&mut self, base: Reg, disp: i32, src: Reg) {
        self.emit_rm(&[0x89], src, base, disp, false);
    }

    pub fn lea(&mut self, dst: Reg, base: Reg, disp: i32) {
        self.emit_rm(&[0x8d], dst, base, disp, true);
    }

    /// Zero-extended byte load: `movzx r32, byte [base + disp]`.
    pub fn movzx_r32_mem8(&mut self, dst: Reg, base: Reg, disp: i32) {
        self.emit_rm(&[0x0f, 0xb6], dst, base, disp, false);
    }

    pub fn mov8_mem_r8(&mut self, base: Reg, disp: i32, src: Reg) {
        self.emit_rm_reg8(&[0x88], src, base, disp);
    }

    pub fn mov_r8_mem8(&mut self, dst: Reg, base: Reg, disp: i32) {
        self.emit_rm_reg8(&[0x8a], dst, base, disp);
    }

    pub fn movsxd(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x63], dst, src, true);
    }

    pub fn movsx_r64_r8(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x0f, 0xbe], dst, src, true);
    }

    pub fn movsx_r64_r16(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x0f, 0xbf], dst, src, true);
    }

    pub fn movzx_r32_r8(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x0f, 0xb6], dst, src, false);
    }

    // ----- stack --------------------------------------------------------

    pub fn push(&mut self, reg: Reg) {
        if reg.high() {
            self.code.push(0x41);
        }
        self.code.push(0x50 + reg.low());
    }

    pub fn pop(&mut self, reg: Reg) {
        if reg.high() {
            self.code.push(0x41);
        }
        self.code.push(0x58 + reg.low());
    }

    pub fn push_rbp(&mut self) {
        self.push(Reg::Rbp);
    }

    pub fn pop_rbp(&mut self) {
        self.pop(Reg::Rbp);
    }

    pub fn mov_rbp_rsp(&mut self) {
        self.code.extend_from_slice(&[0x48, 0x89, 0xe5]);
    }

    pub fn mov_rsp_rbp(&mut self) {
        self.code.extend_from_slice(&[0x48, 0x89, 0xec]);
    }

    pub fn sub_rsp_imm32(&mut self, imm: u32) {
        self.code.extend_from_slice(&[0x48, 0x81, 0xec]);
        self.emit_u32(imm);
    }

    pub fn add_rsp_imm32(&mut self, imm: u32) {
        self.code.extend_from_slice(&[0x48, 0x81, 0xc4]);
        self.emit_u32(imm);
    }

    /// Emit `sub rsp, imm32` with a placeholder and return the offset of the
    /// immediate, so a function frame size can be patched after emission.
    pub fn sub_rsp_placeholder(&mut self) -> usize {
        let start = self.code.len();
        self.sub_rsp_imm32(0);
        start + 3
    }

    // ----- arithmetic / logic ------------------------------------------

    pub fn add_rr(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x01], src, dst, true);
    }

    pub fn sub_rr(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x29], src, dst, true);
    }

    pub fn imul_rr(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x0f, 0xaf], dst, src, true);
    }

    pub fn xor_rr(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x31], src, dst, true);
    }

    pub fn and_rr(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x21], src, dst, true);
    }

    pub fn or_rr(&mut self, dst: Reg, src: Reg) {
        self.emit_rr(&[0x09], src, dst, true);
    }

    pub fn cmp_rr(&mut self, lhs: Reg, rhs: Reg) {
        self.emit_rr(&[0x39], rhs, lhs, true);
    }

    pub fn test_rr(&mut self, lhs: Reg, rhs: Reg) {
        self.emit_rr(&[0x85], rhs, lhs, true);
    }

    pub fn neg_r(&mut self, reg: Reg) {
        self.emit_unary(0xf7, 3, reg, true);
    }

    pub fn not_r(&mut self, reg: Reg) {
        self.emit_unary(0xf7, 2, reg, true);
    }

    pub fn inc_r(&mut self, reg: Reg) {
        self.emit_unary(0xff, 0, reg, true);
    }

    pub fn dec_r(&mut self, reg: Reg) {
        self.emit_unary(0xff, 1, reg, true);
    }

    pub fn add_imm32(&mut self, reg: Reg, imm: i32) {
        self.emit_alu_imm32(0, reg, imm);
    }

    pub fn sub_imm32(&mut self, reg: Reg, imm: i32) {
        self.emit_alu_imm32(5, reg, imm);
    }

    pub fn and_imm32(&mut self, reg: Reg, imm: i32) {
        self.emit_alu_imm32(4, reg, imm);
    }

    fn emit_alu_imm32(&mut self, extension: u8, reg: Reg, imm: i32) {
        self.emit_rex(true, 0, 0, u8::from(reg.high()));
        self.code.push(0x81);
        self.emit_modrm(3, extension, reg.low());
        self.emit_u32(imm as u32);
    }

    pub fn shl_r_imm8(&mut self, reg: Reg, imm: u8) {
        self.emit_shift_imm(4, reg, imm);
    }

    pub fn shr_r_imm8(&mut self, reg: Reg, imm: u8) {
        self.emit_shift_imm(5, reg, imm);
    }

    pub fn sar_r_imm8(&mut self, reg: Reg, imm: u8) {
        self.emit_shift_imm(7, reg, imm);
    }

    fn emit_shift_imm(&mut self, extension: u8, reg: Reg, imm: u8) {
        self.emit_rex(true, 0, 0, u8::from(reg.high()));
        self.code.push(0xc1);
        self.emit_modrm(3, extension, reg.low());
        self.code.push(imm);
    }

    // ----- control flow -------------------------------------------------

    pub fn jmp_label(&mut self, label: &str) {
        self.code.push(0xe9);
        self.emit_rel32_fixup(label);
    }

    pub fn jcc_label(&mut self, cond: Cond, label: &str) {
        self.code.extend_from_slice(&[0x0f, 0x80 + cond.code()]);
        self.emit_rel32_fixup(label);
    }

    pub fn call_label(&mut self, label: &str) {
        self.code.push(0xe8);
        self.emit_rel32_fixup(label);
    }

    pub fn call_reg(&mut self, reg: Reg) {
        if reg.high() {
            self.code.push(0x41);
        }
        self.code.push(0xff);
        self.emit_modrm(3, 2, reg.low());
    }

    pub fn ret(&mut self) {
        self.code.push(0xc3);
    }

    pub fn syscall(&mut self) {
        self.code.extend_from_slice(&[0x0f, 0x05]);
    }

    // ----- condition helpers -------------------------------------------

    pub fn setcc_al(&mut self, cond: Cond) {
        self.emit_rr_reg8(&[0x0f, 0x90 + cond.code()], Reg::Rax, Reg::Rax);
    }

    pub fn setcc(&mut self, cond: Cond, dst: Reg) {
        self.emit_rr_reg8(&[0x0f, 0x90 + cond.code()], dst, dst);
    }

    pub fn cdq(&mut self) {
        self.code.push(0x99);
    }

    pub fn cqo(&mut self) {
        self.code.extend_from_slice(&[0x48, 0x99]);
    }

    pub fn idiv_r32(&mut self, reg: Reg) {
        self.emit_unary(0xf7, 7, reg, false);
    }

    pub fn idiv_r64(&mut self, reg: Reg) {
        self.emit_unary(0xf7, 7, reg, true);
    }

    pub fn div_r32(&mut self, reg: Reg) {
        self.emit_unary(0xf7, 6, reg, false);
    }

    pub fn div_r64(&mut self, reg: Reg) {
        self.emit_unary(0xf7, 6, reg, true);
    }

    // ----- SSE ----------------------------------------------------------

    pub fn movq_xmm_r64(&mut self, xmm: Xmm, reg: Reg) {
        self.emit_sse_rr(&[0x66], &[0x0f, 0x6e], xmm.code(), reg.code(), true);
    }

    pub fn movq_r64_xmm(&mut self, reg: Reg, xmm: Xmm) {
        self.emit_sse_rr(&[0x66], &[0x0f, 0x7e], xmm.code(), reg.code(), true);
    }

    pub fn movd_xmm_r32(&mut self, xmm: Xmm, reg: Reg) {
        self.emit_sse_rr(&[0x66], &[0x0f, 0x6e], xmm.code(), reg.code(), false);
    }

    pub fn movd_r32_xmm(&mut self, reg: Reg, xmm: Xmm) {
        self.emit_sse_rr(&[0x66], &[0x0f, 0x7e], xmm.code(), reg.code(), false);
    }

    pub fn cvtsi2sd(&mut self, xmm: Xmm, reg: Reg) {
        self.emit_sse_rr(&[0xf2], &[0x0f, 0x2a], xmm.code(), reg.code(), true);
    }

    pub fn cvtsi2ss(&mut self, xmm: Xmm, reg: Reg) {
        self.emit_sse_rr(&[0xf3], &[0x0f, 0x2a], xmm.code(), reg.code(), true);
    }

    pub fn cvtsd2ss(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0xf2], &[0x0f, 0x5a], dst.code(), src.code(), false);
    }

    pub fn cvtss2sd(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0xf3], &[0x0f, 0x5a], dst.code(), src.code(), false);
    }

    pub fn addsd(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0xf2], &[0x0f, 0x58], dst.code(), src.code(), false);
    }

    pub fn subsd(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0xf2], &[0x0f, 0x5c], dst.code(), src.code(), false);
    }

    pub fn mulsd(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0xf2], &[0x0f, 0x59], dst.code(), src.code(), false);
    }

    pub fn divsd(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0xf2], &[0x0f, 0x5e], dst.code(), src.code(), false);
    }

    pub fn addss(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0xf3], &[0x0f, 0x58], dst.code(), src.code(), false);
    }

    pub fn subss(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0xf3], &[0x0f, 0x5c], dst.code(), src.code(), false);
    }

    pub fn mulss(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0xf3], &[0x0f, 0x59], dst.code(), src.code(), false);
    }

    pub fn divss(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0xf3], &[0x0f, 0x5e], dst.code(), src.code(), false);
    }

    pub fn ucomisd(&mut self, left: Xmm, right: Xmm) {
        self.emit_sse_rr(&[0x66], &[0x0f, 0x2e], left.code(), right.code(), false);
    }

    pub fn ucomiss(&mut self, left: Xmm, right: Xmm) {
        self.emit_sse_rr(&[], &[0x0f, 0x2e], left.code(), right.code(), false);
    }

    pub fn pxor(&mut self, dst: Xmm, src: Xmm) {
        self.emit_sse_rr(&[0x66], &[0x0f, 0xef], dst.code(), src.code(), false);
    }

    pub fn cvttsd2si(&mut self, dst: Reg, src: Xmm) {
        self.emit_sse_rr(&[0xf2], &[0x0f, 0x2c], dst.code(), src.code(), true);
    }

    pub fn cvttss2si(&mut self, dst: Reg, src: Xmm) {
        self.emit_sse_rr(&[0xf3], &[0x0f, 0x2c], dst.code(), src.code(), true);
    }

    // ----- ELF output ---------------------------------------------------

    /// Resolve labels and emit a static, non-PIE, dynamically-unlinked ELF64
    /// executable for x86-64 Linux.
    pub fn finish(mut self) -> Vec<u8> {
        let code_base = ELF_BASE + CODE_OFFSET as u64;
        let text_size = CODE_OFFSET + self.code.len();
        let data_offset = align_up(text_size, PAGE_SIZE);
        let data_base = ELF_BASE + data_offset as u64;

        let symbol_address = |symbols: &HashMap<String, Symbol>, label: &str| -> u64 {
            let symbol = symbols
                .get(label)
                .unwrap_or_else(|| panic!("undefined label `{label}` in native backend"));
            match symbol.section {
                Section::Code => code_base + symbol.offset as u64,
                Section::Data => data_base + symbol.offset as u64,
            }
        };

        let fixups = std::mem::take(&mut self.fixups);
        for fixup in fixups {
            let target = symbol_address(&self.symbols, &fixup.label);
            match fixup.kind {
                FixupKind::Rel32 => {
                    let field = match fixup.section {
                        Section::Code => code_base + fixup.offset as u64,
                        Section::Data => data_base + fixup.offset as u64,
                    };
                    let rel = target as i64 - (field as i64 + 4);
                    let rel = i32::try_from(rel)
                        .unwrap_or_else(|_| panic!("rel32 out of range for `{}`", fixup.label));
                    match fixup.section {
                        Section::Code => self.code[fixup.offset..fixup.offset + 4]
                            .copy_from_slice(&rel.to_le_bytes()),
                        Section::Data => self.data[fixup.offset..fixup.offset + 4]
                            .copy_from_slice(&rel.to_le_bytes()),
                    }
                }
                FixupKind::Abs32 => {
                    let value = u32::try_from(target)
                        .unwrap_or_else(|_| panic!("abs32 out of range for `{}`", fixup.label));
                    match fixup.section {
                        Section::Code => self.code[fixup.offset..fixup.offset + 4]
                            .copy_from_slice(&value.to_le_bytes()),
                        Section::Data => self.data[fixup.offset..fixup.offset + 4]
                            .copy_from_slice(&value.to_le_bytes()),
                    }
                }
                FixupKind::Abs64 => {
                    match fixup.section {
                        Section::Code => self.code[fixup.offset..fixup.offset + 8]
                            .copy_from_slice(&target.to_le_bytes()),
                        Section::Data => self.data[fixup.offset..fixup.offset + 8]
                            .copy_from_slice(&target.to_le_bytes()),
                    }
                }
            }
        }

        let entry = symbol_address(&self.symbols, "_start");
        let mut output = Vec::with_capacity(data_offset + self.data.len());
        output.extend_from_slice(&elf_header(entry));
        output.extend_from_slice(&program_header(
            1,
            5, // R | X
            0,
            ELF_BASE,
            text_size as u64,
            text_size as u64,
            0x1000,
        ));
        output.extend_from_slice(&program_header(
            1,
            6, // R | W
            data_offset as u64,
            data_base,
            self.data.len() as u64,
            self.data.len() as u64,
            0x1000,
        ));
        output.extend_from_slice(&program_header(
            0x6474_e551, // PT_GNU_STACK
            6,
            0,
            0,
            0,
            0,
            16,
        ));
        output.extend_from_slice(&self.code);
        output.resize(data_offset, 0);
        output.extend_from_slice(&self.data);
        output
    }
}

fn align_up(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

fn elf_header(entry: u64) -> [u8; 64] {
    let mut header = [0u8; 64];
    header[0..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
    header[4] = 2; // ELFCLASS64
    header[5] = 1; // ELFDATA2LSB
    header[6] = 1; // EV_CURRENT
    header[7] = 0; // ELFOSABI_NONE
    header[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
    header[18..20].copy_from_slice(&62u16.to_le_bytes()); // EM_X86_64
    header[20..24].copy_from_slice(&1u32.to_le_bytes()); // EV_CURRENT
    header[24..32].copy_from_slice(&entry.to_le_bytes());
    header[32..40].copy_from_slice(&(ELF_HEADER_SIZE as u64).to_le_bytes());
    header[40..48].copy_from_slice(&0u64.to_le_bytes()); // e_shoff
    header[48..52].copy_from_slice(&0u32.to_le_bytes()); // e_flags
    header[52..54].copy_from_slice(&(ELF_HEADER_SIZE as u16).to_le_bytes());
    header[54..56].copy_from_slice(&(PROGRAM_HEADER_SIZE as u16).to_le_bytes());
    header[56..58].copy_from_slice(&(PROGRAM_HEADER_COUNT as u16).to_le_bytes());
    header[58..60].copy_from_slice(&0u16.to_le_bytes());
    header[60..62].copy_from_slice(&0u16.to_le_bytes());
    header[62..64].copy_from_slice(&0u16.to_le_bytes());
    header
}

fn program_header(
    p_type: u32,
    p_flags: u32,
    p_offset: u64,
    p_vaddr: u64,
    p_filesz: u64,
    p_memsz: u64,
    p_align: u64,
) -> [u8; 56] {
    let mut header = [0u8; 56];
    header[0..4].copy_from_slice(&p_type.to_le_bytes());
    header[4..8].copy_from_slice(&p_flags.to_le_bytes());
    header[8..16].copy_from_slice(&p_offset.to_le_bytes());
    header[16..24].copy_from_slice(&p_vaddr.to_le_bytes());
    header[24..32].copy_from_slice(&p_vaddr.to_le_bytes()); // p_paddr
    header[32..40].copy_from_slice(&p_filesz.to_le_bytes());
    header[40..48].copy_from_slice(&p_memsz.to_le_bytes());
    header[48..56].copy_from_slice(&p_align.to_le_bytes());
    header
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    #[test]
    fn assembles_minimal_static_elf() {
        let mut asm = Assembler::new();
        asm.bind_code("_start");
        asm.mov_r32_imm32(Reg::Rax, 1);
        asm.mov_r32_imm32(Reg::Rdi, 1);
        asm.mov_label_addr(Reg::Rsi, "msg");
        asm.mov_r32_imm32(Reg::Rdx, 3);
        asm.syscall();
        asm.mov_r32_imm32(Reg::Rax, 60);
        asm.mov_r32_imm32(Reg::Rdi, 7);
        asm.syscall();
        asm.bind_data("msg");
        asm.data_bytes(b"hi\n\0");

        let bytes = asm.finish();
        let path = std::env::temp_dir().join(format!(
            "ketla-x86-test-{}",
            std::process::id()
        ));
        std::fs::write(&path, bytes).expect("write test ELF");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("make test ELF executable");
        let output = (0..100)
            .find_map(|attempt| match Command::new(&path).output() {
                Ok(output) => Some(output),
                Err(error)
                    if error.raw_os_error() == Some(26) && attempt + 1 < 100 =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    None
                }
                Err(error) => panic!("run test ELF: {error}"),
            })
            .expect("run test ELF");
        let _ = std::fs::remove_file(&path);
        assert_eq!(String::from_utf8_lossy(&output.stdout), "hi\n");
        assert_eq!(output.status.code(), Some(7));
    }
}
