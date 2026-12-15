//! Derives typed dispatch arguments and host layout checks from active WGSL bindings.

use self::kernels::{kernel_code, kernel_sources, Kernel, KernelSource};
use naga::{AddressSpace, ArraySize, Module, Scalar, ScalarKind, Type, TypeInner};
use std::{fmt::Write, path::PathBuf};

#[path = "src/nodes/sensor/clipping_layout.rs"]
mod clipping_layout;
#[expect(dead_code, reason = "the build only reflects selected kernels")]
#[path = "src/gpu/kernels.rs"]
mod kernels;
#[path = "src/gpu/reflection.rs"]
mod reflection;

pub fn generate() {
    println!("cargo:rerun-if-changed=bindings.rs");
    let dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let sources = kernel_sources();
    macro_rules! calls {
        ($file:literal, $($kernel:ident),+ $(,)?) => {{
            let mut calls = String::from("use crate::graph::contract as node;\n");
            $(
                generate_bindings(&sources, Kernel::$kernel, Some(stringify!($kernel)), &mut calls);
            )+
            std::fs::write(dir.join($file), calls).unwrap();
        }};
    }
    calls!("tone.rs", Tone);
    calls!("sharp_signal.rs", SharpSignal);
    calls!("code_gain.rs", CodeGain);
    calls!("phase_extraction.rs", PhaseExtraction);
    calls!(
        "root_detail.rs",
        CodeRoot,
        CodeDetailVertical,
        CodeDetailHorizontal
    );

    // Both shaders read the same Rust value, even though their modules are separate.
    let mut checks = String::new();
    for kernel in [Kernel::RawColorNeutralize, Kernel::RawColorResponse] {
        generate_bindings(&sources, kernel, None, &mut checks);
    }
    std::fs::write(dir.join("raw_color_layout.rs"), checks).unwrap();
}

fn generate_bindings(
    sources: &[KernelSource],
    kernel: Kernel,
    call: Option<&str>,
    out: &mut String,
) {
    let index = kernel as usize;
    let source = &sources[index];
    let code = kernel_code(index, &source.module);
    let shader = reflection::reflect(&code, source.entry);
    let module = &shader.module;
    let mut fields = String::new();
    let mut bindings = String::new();

    let mut uniforms = 0;
    for binding in shader.bindings {
        let var = &module.global_variables[binding.variable];
        let ty = &module.types[var.ty];
        if var.space == AddressSpace::Uniform {
            uniforms += 1;
            check_uniform(module, ty, out);
        }
        if call.is_none() {
            continue;
        }
        let slot = binding.slot;
        let name = var.name.as_deref().expect("named binding");
        let write = binding.writes;
        let argument = match var.space {
            AddressSpace::Uniform => {
                let params = ty.name.as_deref().expect("named uniform");
                format!("&'a node::Uniform<{params}>")
            }
            AddressSpace::Storage { .. } if ty.name.as_deref() == Some("Table") => {
                let TypeInner::Struct { members, .. } = &ty.inner else {
                    panic!("expected table")
                };
                assert!(!write && members.len() == 1 && members[0].offset == 0);
                let element = array_element(module, &module.types[members[0].ty]);
                format!("&'a node::Table<{element}>")
            }
            AddressSpace::Storage { .. } => {
                let element = array_element(module, ty);
                if write {
                    format!("node::WriteBinding<'a, {element}>")
                } else {
                    format!("node::ReadBinding<'a, {element}>")
                }
            }
            _ => panic!("unsupported binding {name}"),
        };
        writeln!(fields, "pub(super) {name}: {argument},").unwrap();
        writeln!(bindings, "({slot}, self.{name}.into()),").unwrap();
    }
    assert_eq!(uniforms, 1, "{} requires one uniform", kernel.label());
    let Some(name) = call else { return };
    let [x, y, z] = shader.workgroup;
    assert_eq!(z, 1, "expected an image dispatch");
    writeln!(
        out,
        "
        pub(super) struct {name}<'a> {{ {fields} }}
        impl<'a> {name}<'a> {{
            pub(super) fn dispatch<P>(self, ctx: &mut node::Run<P>) {{
                ctx.dispatch(crate::gpu::Kernel::{name}, &mut [{bindings}], [{x}, {y}]);
            }}
        }}"
    )
    .unwrap();
}

fn array_element(module: &Module, ty: &Type) -> &'static str {
    let TypeInner::Array {
        base,
        stride,
        size: ArraySize::Dynamic,
    } = ty.inner
    else {
        panic!("expected a runtime-sized storage array")
    };
    let TypeInner::Scalar(element) = module.types[base].inner else {
        panic!("expected scalar storage elements")
    };
    assert_eq!(stride, u32::from(element.width));
    scalar(element)
}

fn scalar(element: Scalar) -> &'static str {
    match (element.kind, element.width) {
        (ScalarKind::Float, 4) => "f32",
        (ScalarKind::Sint, 4) => "i32",
        (ScalarKind::Uint, 4) => "u32",
        _ => panic!("unsupported shader scalar {element:?}"),
    }
}

fn check_uniform(module: &Module, ty: &Type, out: &mut String) {
    let host = ty.name.as_deref().expect("named uniform");
    let TypeInner::Struct { members, span } = &ty.inner else {
        panic!("expected uniform struct")
    };
    writeln!(
        out,
        "const _: () = assert!(std::mem::size_of::<{host}>() == {span});"
    )
    .unwrap();
    for field in members {
        let name = field.name.as_deref().expect("named field");
        let offset = field.offset;
        let TypeInner::Vector {
            size,
            scalar: element,
        } = module.types[field.ty].inner
        else {
            panic!("unsupported uniform field {host}.{name}")
        };
        let element = scalar(element);
        let width = size as u8;
        writeln!(
            out,
            "
            const _: () = assert!(std::mem::offset_of!({host}, {name}) == {offset});
            const _: fn(&{host}) -> &[{element}; {width}] = |p| &p.{name};"
        )
        .unwrap();
    }
}
