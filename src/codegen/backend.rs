//! LLVM: optimization, running in memory, object files and linking.
use crate::diag::*;
use inkwell::OptimizationLevel;
use inkwell::context::Context;
use inkwell::memory_buffer::MemoryBuffer;
use inkwell::module::Module;
use inkwell::passes::PassBuilderOptions;
use inkwell::targets::*;
use std::path::Path;

macro_rules! runtime { ($($n:ident)*) => {
    unsafe extern "C" { $(fn $n();)* fn ling_start(base: *const u8); fn ling_flush(); fn ling_exc_check(at: *const u8); static ling_exc_flag: i64; static ling_exc_value: [i64; 2]; }
    fn symbols() -> Vec<(&'static str, usize)> { vec![$((stringify!($n), $n as *const () as usize),)* ("ling_flush", ling_flush as *const () as usize), ("ling_exc_flag", &raw const ling_exc_flag as usize), ("ling_exc_value", &raw const ling_exc_value as usize)] }
} }
runtime! {
    ling_alloc ling_root ling_trap ling_trap_text ling_trap_index ling_trap_key ling_text_new ling_text_from_c ling_text_concat ling_text_eq ling_text_cmp ling_text_len ling_text_slice ling_text_at ling_text_next
    ling_text_contains ling_text_starts ling_text_ends ling_text_repeat ling_text_upper ling_text_lower ling_text_trim ling_text_replace ling_text_to_int ling_text_to_float ling_text_split ling_text_join ling_char_text ling_read_line
    ling_sb_new ling_sb_c ling_sb_text ling_sb_quoted ling_sb_int ling_sb_uint ling_sb_float ling_sb_single ling_sb_char ling_sb_done ling_sb_print
    ling_list_new ling_list_push ling_list_extend ling_list_concat ling_list_slice ling_list_reverse ling_list_sort
    ling_map_new ling_map_get ling_map_set ling_map_delete ling_map_next
    ling_any_eq ling_any_op ling_any_neg ling_any_truthy ling_any_show ling_any_as ling_any_fn ling_any_len ling_any_item ling_any_field ling_any_method ling_any_push ling_any_contains ling_any_delete ling_any_next ling_any_slice
    ling_ipow ling_is_a ling_method ling_throw
}

static RUNTIME: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libling_runtime.a"));
static START: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libling_start.a"));

fn bug(m: String) -> Box<Diag> {
    Box::new(
        Diag::error(
            format!("this is a mistake in Ling, not in your program: {m}"),
            Span::default(),
        )
        .help("please report it, together with the program"),
    )
}

fn machine(triple: Option<&str>, level: u32) -> Res<TargetMachine> {
    let host = triple.is_none();
    if host {
        Target::initialize_native(&InitializationConfig::default()).map_err(bug)?
    } else {
        Target::initialize_all(&InitializationConfig::default())
    }
    let t = match triple {
        Some(t) => TargetTriple::create(t),
        None => TargetMachine::get_default_triple(),
    };
    let o = match level {
        0 => OptimizationLevel::None,
        1 => OptimizationLevel::Less,
        2 => OptimizationLevel::Default,
        _ => OptimizationLevel::Aggressive,
    };
    Target::from_triple(&t)
        .map_err(|e| {
            Box::new(Diag::error(
                format!(
                    "cannot build for `{}`: {e}",
                    triple.unwrap_or("this computer")
                ),
                Span::default(),
            ))
        })?
        .create_target_machine(&t, "generic", "", o, RelocMode::PIC, CodeModel::Default)
        .ok_or_else(|| bug("there is no target machine".into()))
}
fn module<'c>(c: &'c Context, ir: &str, m: &TargetMachine, level: u32) -> Res<Module<'c>> {
    let b = MemoryBuffer::create_from_memory_range_copy(format!("{ir}\0").as_bytes(), "program");
    let md = c.create_module_from_ir(b).map_err(|e| {
        if std::env::var("LING_DEBUG").is_ok() {
            let _ = std::fs::write("/tmp/ling-bad.ll", ir);
        }
        bug(e.to_string())
    })?;
    md.set_triple(&m.get_triple());
    md.set_data_layout(&m.get_target_data().get_data_layout());
    md.verify().map_err(|e| bug(e.to_string()))?;
    md.run_passes(
        &format!("default<O{}>", level.min(3)),
        m,
        PassBuilderOptions::create(),
    )
    .map_err(|e| bug(e.to_string()))?;
    Ok(md)
}

pub fn optimized(ir: &str, level: u32, triple: Option<&str>) -> Res<String> {
    let m = machine(triple, level)?;
    let c = Context::create();
    Ok(module(&c, ir, &m, level)?.print_to_string().to_string())
}
pub fn assembly(ir: &str, level: u32, triple: Option<&str>) -> Res<String> {
    let m = machine(triple, level)?;
    let c = Context::create();
    let md = module(&c, ir, &m, level)?;
    let b = m
        .write_to_memory_buffer(&md, FileType::Assembly)
        .map_err(|e| bug(e.to_string()))?;
    Ok(String::from_utf8_lossy(b.as_slice())
        .trim_end_matches('\0')
        .to_string())
}
pub fn object(ir: &str, level: u32, triple: Option<&str>, out: &Path) -> Res<()> {
    let m = machine(triple, level)?;
    let c = Context::create();
    let md = module(&c, ir, &m, level)?;
    m.write_to_file(&md, FileType::Object, out).map_err(|e| {
        Box::new(Diag::error(
            format!("cannot write `{}`: {e}", out.display()),
            Span::default(),
        ))
    })
}
/// Compiles in memory and starts the program. Its output goes where the output of `ling` goes.
pub fn run(ir: &str, level: u32, libs: &[S]) -> Res<()> {
    let m = machine(None, level)?;
    let c = Context::create();
    let md = module(&c, ir, &m, level)?;
    for l in libs {
        for n in [
            format!("lib{l}.so"),
            format!("lib{l}.dylib"),
            format!("{l}.dll"),
        ] {
            if inkwell::support::load_library_permanently(Path::new(&n)).is_ok() {
                break;
            }
        }
    }
    let e = md
        .create_jit_execution_engine(if level == 0 {
            OptimizationLevel::None
        } else {
            OptimizationLevel::Default
        })
        .map_err(|e| bug(e.to_string()))?;
    for (n, a) in symbols() {
        if let Some(f) = md.get_function(n) {
            e.add_global_mapping(&f, a)
        }
        if let Some(g) = md.get_global(n) {
            e.add_global_mapping(&g, a)
        }
    }
    let f = e
        .get_function_address("ling_main")
        .map_err(|e| bug(format!("{e:?}")))?;
    // deep recursion is normal in many languages, so the program gets a large stack
    let t = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(move || unsafe {
            let base = 0u8;
            ling_start(&base);
            let f: extern "C" fn() = std::mem::transmute(f);
            f();
            ling_exc_check(c"".as_ptr() as *const u8);
            ling_flush();
        })
        .map_err(|e| bug(e.to_string()))?;
    t.join()
        .map_err(|_| bug("the program ended in an unexpected way".into()))
}
/// Links an object file with the runtime. This uses the C compiler of the system as a linker.
pub fn link(obj: &Path, libs: &[S], out: &Path) -> Res<()> {
    let dir = obj.parent().unwrap();
    let (rt, st) = (dir.join("libling_runtime.a"), dir.join("libling_start.a"));
    let io = |e: std::io::Error| {
        Box::new(Diag::error(
            format!("cannot write a temporary file: {e}"),
            Span::default(),
        ))
    };
    std::fs::write(&rt, RUNTIME).map_err(io)?;
    std::fs::write(&st, START).map_err(io)?;
    let list = std::env::var("CC").map(|c| vec![c]).unwrap_or(vec![
        "cc".into(),
        "clang".into(),
        "gcc".into(),
    ]);
    for cc in list {
        let r = std::process::Command::new(&cc)
            .arg(obj)
            .arg(&st)
            .arg(&rt)
            .args(libs.iter().map(|l| format!("-l{l}")))
            .args(if cfg!(windows) {
                vec![]
            } else {
                vec!["-lm", "-lpthread"]
            })
            .arg("-o")
            .arg(out)
            .output();
        match r {
            Ok(o) if o.status.success() => return Ok(()),
            Ok(o) => {
                return Err(Box::new(Diag::error(
                    format!("linking failed:\n{}", String::from_utf8_lossy(&o.stderr)),
                    Span::default(),
                )));
            }
            Err(_) => continue,
        }
    }
    Err(Box::new(
        Diag::error("no linker was found", Span::default())
            .help("install a C compiler such as clang or gcc, or name one in the variable CC"),
    ))
}
