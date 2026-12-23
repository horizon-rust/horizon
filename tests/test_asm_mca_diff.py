"""Offline tests for tools/asm_mca_diff.py with synthetic assembly fixtures."""
import importlib.util
import json
from pathlib import Path
import sys
import unittest

TOOL = Path(__file__).resolve().parents[1] / "tools/asm_mca_diff.py"
SPEC = importlib.util.spec_from_file_location("asm_mca_diff", TOOL)
mca = importlib.util.module_from_spec(SPEC)
sys.modules["asm_mca_diff"] = mca
SPEC.loader.exec_module(mca)

X86_ASM = """\
    .text
    .globl _ZN3foo3bar17h0123456789abcdefE
    .type _ZN3foo3bar17h0123456789abcdefE,@function
_ZN3foo3bar17h0123456789abcdefE:
    .cfi_startproc
    pushq %rbp
    subq $32, %rsp
    movq (%rdi), %rax
    addq (%rsp), %rax
    vmovd %eax, %xmm0
    callq _ZN5alloc3vec12do_reserve17h1111111111111111E
    callq panic_bounds_check
    vmovdqu (%rdi), %ymm0
    vzeroupper
.LBB17_3:
    vmovdqu %ymm0, %ymm1
    vpaddd %ymm1, %ymm0, %ymm2
    vfmadd213ps %ymm2, %ymm0, %ymm1
    jne .LBB17_3
    addq $32, %rsp
    popq %rbp
    retq
    .cfi_endproc
    .size _ZN3foo3bar17h0123456789abcdefE, .-_ZN3foo3bar17h0123456789abcdefE
"""

NESTED_ASM = """\
    .globl nested
nested:
.Louter:
    movq %rax, %rbx
    addq $1, %rbx
.Lshort:
    nop
    je .Lshort
.Linner:
    movq %rax, %rcx
    addq $1, %rcx
    subq %rdx, %rcx
    jne .Linner
    cmp %rax, %rax
    jne .Louter
    retq
"""

ARM_ASM = """\
    .globl arm_fn
arm_fn:
    stp x29, x30, [sp, #-16]!
    ldr q0, [x0]
    add v1.4s, v0.4s, v2.4s
    bl horizon_simd::helper
    ldp x29, x30, [sp], #16
    ret
"""

TRAP_ASM = """\
    .globl traps
traps:
    vmaskmovps %ymm0, %ymm1, (%rdi)
    vgatherdps %ymm0, (%rdi), %ymm1
    popcnt %rax, %rbx
    lzcnt %rcx, %rdx
"""

MISSING_ASM = """\
    .globl present
present:
    retq
"""


class FakeDemangler:
    def __init__(self, mapping):
        self.mapping = mapping

    def map(self, names):
        return {name: self.mapping.get(name, name) for name in names}


class ParseTests(unittest.TestCase):
    def test_parse_finds_top_level_symbols_and_ignores_directives_and_comments(self):
        symbols = mca.parse_asm(X86_ASM)
        self.assertEqual(list(symbols), ["_ZN3foo3bar17h0123456789abcdefE"])
        symbol = symbols["_ZN3foo3bar17h0123456789abcdefE"]
        self.assertEqual(len(symbol.instructions), 16)
        self.assertEqual(symbol.instructions[0].mnemonic, "pushq")
        self.assertNotIn("cfi_startproc", [i.mnemonic for i in symbol.instructions])
        self.assertTrue(any(kind == "label" and value == ".LBB17_3" for kind, value in symbol.items))

    def test_canonical_name_strips_rust_v0_hash_and_uses_demangled_name(self):
        self.assertEqual(mca.canonical_name("_RNvCs123_3foo3bar"), "_RNvCs123_3foo3bar")
        self.assertEqual(mca.canonical_name("a::b::c::h0123456789abcdef"), "a::b::c")
        self.assertEqual(mca.canonical_name("_Z...", "demo::func::h0123456789abcdef"), "demo::func")

    def test_missing_demangler_keeps_raw_names(self):
        demangler = mca.Demangler(tool="/no/such/llvm-cxxfilt")
        self.assertEqual(demangler.map(["_ZN3foo3barE"]), {"_ZN3foo3barE": "_ZN3foo3barE"})


class LoopTests(unittest.TestCase):
    def test_extracts_only_innermost_loops_of_at_least_four_instructions(self):
        symbols = mca.parse_asm(NESTED_ASM)
        loops = mca.extract_loops(symbols["nested"].items)
        self.assertEqual([loop.label for loop in loops], [".Linner"])
        self.assertEqual(len(loops[0].instructions), 4)
        self.assertEqual(loops[0].instructions[-1].mnemonic, "jne")


class MetricsTests(unittest.TestCase):
    def test_structural_metrics_count_vectors_frame_slots_calls_and_traps(self):
        symbols = mca.parse_asm(X86_ASM)
        symbol = symbols["_ZN3foo3bar17h0123456789abcdefE"]
        loops = mca.extract_loops(symbol.items)
        metrics = mca.structural_metrics(symbol.instructions, loops)
        self.assertEqual(metrics["instructions"], 16)
        self.assertEqual(metrics["vectors"], {"zmm": 0, "ymm": 4, "xmm": 1, "neon": 0})
        self.assertEqual(metrics["stack_frame"], 32)
        self.assertEqual(metrics["stack_slot_ops"], 1)
        self.assertEqual(metrics["calls"], 2)
        self.assertEqual(metrics["callees"], ["_ZN5alloc3vec12do_reserve17h1111111111111111E",
                                              "panic_bounds_check"])
        self.assertEqual(metrics["traps"], {"vzeroupper": 1, "vzeroupper_in_loop": 0, "vmaskmov": 0,
                                            "vgather": 0, "fma": 1, "popcnt_lzcnt": 0})

    def test_trap_mnemonics_and_arm_neon_and_frame_counts(self):
        traps = mca.structural_metrics(mca.parse_asm(TRAP_ASM)["traps"].instructions)
        self.assertEqual(traps["traps"]["vmaskmov"], 1)
        self.assertEqual(traps["traps"]["vgather"], 1)
        self.assertEqual(traps["traps"]["popcnt_lzcnt"], 2)
        self.assertEqual(traps["vectors"], {"zmm": 0, "ymm": 2, "xmm": 0, "neon": 0})
        arm = mca.parse_asm(ARM_ASM)["arm_fn"]
        metrics = mca.structural_metrics(arm.instructions)
        self.assertEqual(metrics["vectors"]["neon"], 2)
        self.assertEqual(metrics["stack_frame"], 16)
        self.assertEqual(metrics["stack_slot_ops"], 0)
        self.assertEqual(metrics["callees"], ["horizon_simd::helper"])

    def test_in_loop_vzeroupper_is_reported_separately(self):
        symbols = mca.parse_asm(X86_ASM.replace("    vzeroupper\n.LBB17_3:", ".LBB17_3:\n    vzeroupper"))
        symbol = symbols["_ZN3foo3bar17h0123456789abcdefE"]
        loops = mca.extract_loops(symbol.items)
        metrics = mca.structural_metrics(symbol.instructions, loops)
        self.assertEqual(metrics["traps"]["vzeroupper"], 1)
        self.assertEqual(metrics["traps"]["vzeroupper_in_loop"], 1)


class McaTests(unittest.TestCase):
    def test_parses_llvm_mca_summary_json(self):
        payload = json.dumps({"SummaryView": {"BlockRThroughput": 7.5, "IPC": 0.5,
                                              "uOps Per Cycle": 1.0, "TotalCycles": 1601}})
        got = mca.parse_mca_json(payload, 10, 100)
        self.assertEqual(got["block_rthroughput"], 7.5)
        self.assertEqual(got["ipc"], 0.5)
        self.assertEqual(got["uops_per_iteration"], 20.0)
        self.assertEqual(got["total_cycles"], 1601.0)
        self.assertEqual(got["instructions"], 10)

    def test_bad_or_missing_summary_is_skipped(self):
        self.assertIsNone(mca.parse_mca_json("not json", 10, 100))
        self.assertIsNone(mca.parse_mca_json('{"CodeRegion": {}}', 10, 100))
        self.assertIsNone(mca.run_mca([], "skylake", exe="/no/such/llvm-mca"))

    def test_cpus_are_filtered_by_target(self):
        self.assertEqual(mca.cpus_for_target("x86_64-unknown-linux-gnu"), ["skylake", "znver4"])
        self.assertEqual(mca.cpus_for_target("aarch64-unknown-linux-gnu"),
                         ["cortex-a55", "apple-m1", "neoverse-v1"])
        self.assertEqual(mca.cpus_for_target("aarch64-unknown-linux-gnu", ["skylake"]), [])
        self.assertEqual(mca.cpus_for_target("riscv64gc-unknown-linux-gnu", ["skylake"]), ["skylake"])


class DiffTests(unittest.TestCase):
    def test_diff_reports_added_removed_changed_and_flags_new_callees(self):
        base_asm = MISSING_ASM + """\
    .globl keep
keep:
    callq old_helper
    retq
    .globl gone
gone:
    retq
"""
        head_asm = base_asm.replace("    .globl gone\ngone:\n    retq\n", "") + """\
    .globl added
added:
    retq
"""
        head_asm = head_asm.replace("callq old_helper",
                                    "callq _ZN5alloc3vec12do_reserveE\n    callq panic_bounds_check\n"
                                    "    callq horizon_simd::helper")
        demangler = FakeDemangler({"_ZN5alloc3vec12do_reserveE": "alloc::vec::do_reserve"})
        base = mca.analyze_assembly(base_asm, demangler)
        head = mca.analyze_assembly(head_asm, demangler)
        rows = {row["symbol"]: row for row in mca.diff_reports(base, head)}
        self.assertEqual(rows["added"]["status"], "added")
        self.assertEqual(rows["gone"]["status"], "removed")
        changed = rows["keep"]
        self.assertEqual(changed["status"], "changed")
        self.assertEqual(changed["delta"]["calls"], 2)
        self.assertEqual(changed["added_callees"], ["alloc::vec::do_reserve", "horizon_simd::helper",
                                                    "panic_bounds_check"])
        self.assertEqual(changed["removed_callees"], ["old_helper"])
        self.assertEqual(changed["flags"]["alloc::vec::do_reserve"], ["alloc"])
        self.assertEqual(changed["flags"]["horizon_simd::helper"], ["uninlined_horizon_simd"])
        self.assertEqual(changed["flags"]["panic_bounds_check"], ["panic"])

    def test_identical_reports_have_no_rows(self):
        base = mca.analyze_assembly(X86_ASM)
        self.assertEqual(mca.diff_reports(base, base), [])


class RenderTests(unittest.TestCase):
    REPORT = {
        "crate": "demo",
        "base": "abc123",
        "targets": {"x86_64-unknown-linux-gnu": {}},
        "notes": ["skipped head aarch64: linker missing"],
        "symbols": [{
            "symbol": "demo::func",
            "status": "changed",
            "target": "x86_64-unknown-linux-gnu",
            "delta": {"instructions": 2, "stack_frame": 0, "stack_slot_ops": 1, "calls": 1,
                      "vectors": {"zmm": 0, "ymm": 1, "xmm": 0, "neon": 0},
                      "traps": {"vzeroupper": 0, "vzeroupper_in_loop": 0, "vmaskmov": 0, "vgather": 0,
                                "fma": 0, "popcnt_lzcnt": 0}},
            "added_callees": ["demo::panic"],
            "removed_callees": [],
            "flags": {"demo::panic": ["panic"]},
            "mca": {"loop .L1@skylake": {"loop": "loop .L1", "cpu": "skylake",
                                         "block_rthroughput": 8.0, "ipc": 2.33,
                                         "uops_per_iteration": 23.0, "total_cycles": 816.0,
                                         "instructions": 10, "iterations": 100}},
        }],
    }

    def test_json_is_machine_readable_and_contains_deltas(self):
        data = json.loads(mca.render_json(self.REPORT))
        self.assertEqual(data["symbols"][0]["delta"]["instructions"], 2)
        self.assertEqual(data["symbols"][0]["mca"]["loop .L1@skylake"]["cpu"], "skylake")

    def test_text_and_markdown_include_notes_symbols_callees_and_mca_table(self):
        text = mca.render_text(self.REPORT)
        self.assertIn("note: skipped head", text)
        self.assertIn("changed: demo::func", text)
        self.assertIn("demo::panic: panic", text)
        self.assertIn("rthroughput=8.0", text)
        markdown = mca.render_md(self.REPORT)
        self.assertIn("| `demo::func` | changed | +2 |", markdown)
        self.assertIn("| `demo::func` (loop .L1) | `skylake` | 8.0 | 2.33 |", markdown)
        self.assertIn("Note: skipped head", markdown)


if __name__ == "__main__":
    unittest.main()
