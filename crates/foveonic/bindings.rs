//! Discovers compute entries in each assembled shader and generates scoped kernel handles and checked calls.

use naga::{AddressSpace, ArraySize, Module as Shader, Scalar, ScalarKind, Type, TypeInner};
use std::{collections::BTreeMap, fmt::Write, fs, path::PathBuf};

#[path = "src/gpu/reflection.rs"]
mod reflection;
#[path = "src/gpu/registry.rs"]
mod registry;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Compilation {
    Startup,
    Test,
    ColorField,
}

struct Module {
    generate_calls: bool,
    name: &'static str,
    code: String,
    compilation: Compilation,
}

impl Module {
    fn new(name: &'static str, helpers: &[&str], source: &str) -> Self {
        let mut code = String::new();
        for helper in helpers {
            writeln!(code, "{helper}").unwrap();
        }
        code.push_str(source);
        Self {
            name,
            code,
            generate_calls: true,
            compilation: Compilation::Startup,
        }
    }

    fn handles_only(mut self) -> Self {
        self.generate_calls = false;
        self
    }
    fn part(mut self, source: &str) -> Self {
        self.code.push('\n');
        self.code.push_str(source);
        self
    }

    fn compile(mut self, when: Compilation) -> Self {
        self.compilation = when;
        self
    }
}

#[derive(Default)]
struct Namespace {
    children: BTreeMap<String, Namespace>,
    items: String,
}

impl Namespace {
    fn module(&mut self, path: &str) -> &mut String {
        let mut scope = self;
        for name in path.split("::") {
            scope = scope.children.entry(name.to_owned()).or_default();
        }
        &mut scope.items
    }

    fn emit(self, out: &mut String) {
        out.push_str(&self.items);
        for (name, child) in self.children {
            writeln!(out, "pub(crate) mod {name} {{").unwrap();
            child.emit(out);
            out.push('}');
        }
    }
}

pub fn generate() {
    println!("cargo:rerun-if-changed=bindings.rs");
    let dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let mut tree = Namespace::default();
    let mut sources = String::new();
    let mut labels = String::new();
    let mut field = String::new();
    let mut access = String::new();
    let mut arms = String::new();

    // Test pipelines follow the ordinary ones. Lazy indices start after whichever
    // startup table this target compiled, even in a reused build directory.
    let mut modules = registry::modules();
    modules.sort_by(|(a, x), (b, y)| (x.compilation, a).cmp(&(y.compilation, b)));
    let mut startup = 0u16;
    let mut lazy = 0u16;
    for (i, (path, m)) in modules.into_iter().enumerate() {
        let items = tree.module(&path);
        assert!(items.is_empty(), "duplicate shader module {path}");
        let parsed = naga::front::wgsl::parse_str(&m.code)
            .unwrap_or_else(|e| panic!("{path}: {}", e.emit_to_string(&m.code)));
        assert!(
            !parsed.entry_points.is_empty(),
            "{path} has no compute entries"
        );
        let file = format!("module{i}.wgsl");
        fs::write(dir.join(&file), &m.code).unwrap();
        let embed = format!(r#"include_str!(concat!(env!("OUT_DIR"), "/{file}"))"#);
        let cfg = if m.compilation == Compilation::Test {
            "#[cfg(test)]"
        } else {
            ""
        };
        if m.compilation == Compilation::ColorField {
            writeln!(field, "({embed}, &[").unwrap();
        }
        let mut bindings = String::new();
        for entry in parsed.entry_points {
            let function = entry.name;
            assert_eq!(
                entry.stage,
                naga::ShaderStage::Compute,
                "{path}::{function}"
            );
            let label = format!("{path}::{function}");
            writeln!(labels, "{cfg} {label:?},").unwrap();
            let index = if m.compilation == Compilation::ColorField {
                let reflected = reflection::reflect(&m.code, &function, &label);
                let (mut used, mut writes) = (0u32, 0u32);
                for arg in reflected.bindings {
                    let bit = 1u32
                        .checked_shl(arg.slot)
                        .expect("field shader binding exceeds mask");
                    used |= bit;
                    if arg.writes {
                        writes |= bit;
                    }
                }
                let [x, y, z] = reflected.workgroup;
                assert_eq!([y, z], [1, 1]);
                writeln!(
                    access,
                    "FieldAccess {{ used: {used}, writes: {writes}, width: {x} }},"
                )
                .unwrap();
                writeln!(field, "{function:?},").unwrap();
                let index = format!("crate::gpu::kernels::Kernel::field({lazy})");
                lazy += 1;
                index
            } else {
                writeln!(
                    sources,
                    "{cfg} KernelSource {{module:{embed},entry:{function:?}}},"
                )
                .unwrap();
                let index = format!("crate::gpu::kernels::Kernel({startup})");
                startup += 1;
                index
            };
            let key = function.to_ascii_uppercase();
            writeln!(
                items,
                "{cfg} pub(crate) const {key}: crate::gpu::Kernel = {index};"
            )
            .unwrap();
            if m.generate_calls && m.compilation != Compilation::ColorField {
                let call = call_name(&function);
                generate_bindings(
                    reflection::reflect(&m.code, &function, &label),
                    &label,
                    &call,
                    &format!("{path}::{key}"),
                    &mut bindings,
                );
            }
        }
        if m.compilation == Compilation::ColorField {
            writeln!(field, "]),").unwrap();
        }
        if !bindings.is_empty() {
            writeln!(arms, "({path}) => {{ {bindings} }};").unwrap();
        }
    }
    let mut generated = String::from("pub(crate) mod shader {");
    tree.emit(&mut generated);
    generated.push('}');
    // Replace all macro arms together so a removed shader cannot leave a usable call.
    writeln!(
        generated,
        "
        pub(super) static LABELS: &[&str] = &[{labels}];
        pub(super) static SOURCES: &[KernelSource] = &[{sources}];
        pub(super) static FIELD_ACCESS: &[FieldAccess] = &[{access}];
        pub(super) static FIELD_MODULES: &[(&str, &[&str])] = &[{field}];
        macro_rules! bindings {{ {arms} }}
        pub(crate) use bindings;
    "
    )
    .unwrap();
    fs::write(dir.join("kernels.rs"), generated).unwrap();
}

fn call_name(function: &str) -> String {
    let mut name = String::new();
    for word in function.split('_') {
        let mut letters = word.chars();
        if let Some(first) = letters.next() {
            name.push(first.to_ascii_uppercase());
            name.push_str(letters.as_str());
        }
    }
    name
}

fn generate_bindings(
    shader: reflection::Shader,
    label: &str,
    name: &str,
    key: &str,
    out: &mut String,
) {
    let module = &shader.module;
    let mut fields = String::new();
    let mut bindings = String::new();

    for binding in shader.bindings {
        let var = &module.global_variables[binding.variable];
        let ty = &module.types[var.ty];
        let slot = binding.slot;
        let name = var.name.as_deref().expect("named binding");
        let write = binding.writes;
        let argument = match var.space {
            AddressSpace::Uniform => {
                let (params, _) = match ty.inner {
                    TypeInner::Vector { size, scalar } => vector_type(size, scalar),
                    _ => check_record(module, ty, out),
                };
                format!("&'a $crate::graph::contract::Uniform<{params}>")
            }
            AddressSpace::Storage { .. } if ty.name.as_deref() == Some("Table") => {
                let TypeInner::Struct { members, .. } = &ty.inner else {
                    panic!("expected table")
                };
                assert!(!write && members.len() == 1 && members[0].offset == 0);
                let element = array_element(module, &module.types[members[0].ty]);
                format!("&'a $crate::graph::contract::Table<{element}>")
            }
            AddressSpace::Storage { .. } => {
                let element = match ty.inner {
                    TypeInner::Array {
                        base,
                        stride,
                        size: ArraySize::Dynamic,
                    } if matches!(module.types[base].inner, TypeInner::Struct { .. }) => {
                        let (name, _) = check_record(module, &module.types[base], out);
                        writeln!(
                            out,
                            "const _: () = assert!(std::mem::size_of::<{name}>() == {stride});"
                        )
                        .unwrap();
                        name
                    }
                    _ => array_element(module, ty),
                };
                if write {
                    format!("$crate::graph::contract::WriteBinding<'a, {element}>")
                } else {
                    format!("$crate::graph::contract::ReadBinding<'a, {element}>")
                }
            }
            _ => panic!("{label}: unsupported binding {name}"),
        };
        writeln!(fields, "pub(super) {name}: {argument},").unwrap();
        writeln!(bindings, "({slot}, self.{name}.into()),").unwrap();
    }

    let [x, y, z] = shader.workgroup;
    assert_eq!(z, 1, "{label}: expected an image dispatch");
    writeln!(
        out,
        r#"
        pub(super) struct {name}<'a> {{ {fields} }}
        impl<'a> {name}<'a> {{
            pub(super) const WORKGROUP: [u32; 2] = [{x}, {y}];
            #[allow(dead_code, reason = "a kernel may always run over an explicit grid")]
            pub(super) fn dispatch<P>(self, ctx: &mut $crate::graph::contract::Run<P>) {{
                self.dispatch_over(ctx.gpu, ctx.extent);
            }}
            pub(super) fn dispatch_over(self, gpu: &$crate::gpu::Context, extent: [u32; 2]) {{
                self.dispatch_groups(gpu, Self::groups(extent));
            }}
            pub(super) fn groups([w, h]: [u32; 2]) -> [u32; 2] {{
                let [x, y] = Self::WORKGROUP;
                [w.div_ceil(x), h.div_ceil(y)]
            }}
            #[allow(clippy::disallowed_methods, reason = "generated calls lower checked arguments to GPU bindings here")]
            pub(super) fn dispatch_groups(self, gpu: &$crate::gpu::Context, groups: [u32; 2]) {{
                gpu.dispatch($crate::gpu::shader::{key}, &mut [{bindings}], groups);
            }}
        }}"#
    )
    .unwrap();
}

fn array_element(module: &Shader, ty: &Type) -> String {
    let TypeInner::Array {
        base,
        stride,
        size: ArraySize::Dynamic,
    } = ty.inner
    else {
        panic!("expected a runtime-sized storage array")
    };
    let (rust_type, bytes) = match module.types[base].inner {
        // Atomic access changes the shader operations, but the storage layout is scalar.
        TypeInner::Scalar(element) | TypeInner::Atomic(element) => scalar_type(element),
        TypeInner::Vector { size, scalar } => vector_type(size, scalar),
        _ => panic!("expected scalar, atomic or vector storage elements"),
    };
    assert_eq!(stride, bytes, "padded storage element");
    rust_type
}

fn scalar_type(element: Scalar) -> (String, u32) {
    (scalar(element).to_owned(), u32::from(element.width))
}

fn vector_type(size: naga::VectorSize, element: Scalar) -> (String, u32) {
    let width = size as u8;
    let bytes = u32::from(width) * u32::from(element.width);
    (format!("[{}; {width}]", scalar(element)), bytes)
}

fn scalar(element: Scalar) -> &'static str {
    match (element.kind, element.width) {
        (ScalarKind::Float, 4) => "f32",
        (ScalarKind::Sint, 4) => "i32",
        (ScalarKind::Uint, 4) => "u32",
        _ => panic!("unsupported shader scalar {element:?}"),
    }
}

fn check_record(module: &Shader, ty: &Type, out: &mut String) -> (String, u32) {
    let host = ty.name.as_deref().expect("named shader record");
    let TypeInner::Struct { members, span } = &ty.inner else {
        panic!("expected shader record")
    };
    writeln!(
        out,
        "const _: () = assert!(std::mem::size_of::<{host}>() == {span});"
    )
    .unwrap();
    for field in members {
        let name = field.name.as_deref().expect("named field");
        let offset = field.offset;
        let (item, array) = match module.types[field.ty].inner {
            TypeInner::Array {
                base,
                size: ArraySize::Constant(count),
                stride,
            } => (&module.types[base], Some((count, stride))),
            _ => (&module.types[field.ty], None),
        };
        let (mut rust_type, bytes) = match item.inner {
            TypeInner::Scalar(element) => scalar_type(element),
            TypeInner::Vector { size, scalar } => vector_type(size, scalar),
            TypeInner::Struct { .. } => check_record(module, item, out),
            _ => panic!("unsupported shader field {host}.{name}"),
        };
        if let Some((count, stride)) = array {
            assert_eq!(stride, bytes, "padded shader field {host}.{name}");
            rust_type = format!("[{rust_type}; {count}]");
        }
        writeln!(
            out,
            "
            const _: () = assert!(std::mem::offset_of!({host}, {name}) == {offset});
            const _: fn(&{host}) -> &{rust_type} = |p| &p.{name};"
        )
        .unwrap();
    }
    (host.to_owned(), *span)
}
