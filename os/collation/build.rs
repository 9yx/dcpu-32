//! Bake the root collation tables and Russian tailoring for the guest.
use std::{env, fs::File, io::Write, path::Path};

use databake::{Bake, CrateEnv};
use icu_collator::provider::{self as collation, *};
use icu_locale_core::locale;
use icu_normalizer::provider::{self as normalization, NormalizerNfdDataV1, NormalizerNfdTablesV1};
use icu_provider::prelude::*;
use icu_provider::prelude::yoke::Yokeable;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let output = env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR");
    let mut file = File::create(Path::new(&output).join("collation_data.rs")).unwrap();
    let russian = locale!("ru").into();
    let russian = DataRequest {
        id: DataIdentifierBorrowed::for_locale(&russian),
        ..Default::default()
    };
    let root = DataRequest::default();
    let provider = collation::Baked;
    write_marker::<CollationRootV1>(&mut file, "CollationRootV1", &provider, root);
    write_marker::<CollationSpecialPrimariesV1>(&mut file, "CollationSpecialPrimariesV1", &provider, root);
    write_marker::<CollationJamoV1>(&mut file, "CollationJamoV1", &provider, root);
    write_provider::<CollationMetadataV1>(&mut file, "CollationMetadataV1", &provider, russian, Some(root));
    write_marker::<CollationTailoringV1>(&mut file, "CollationTailoringV1", &provider, russian);
    write_marker::<CollationReorderingV1>(&mut file, "CollationReorderingV1", &provider, russian);
    write_marker::<CollationDiacriticsV1>(&mut file, "CollationDiacriticsV1", &provider, root);
    write_marker::<NormalizerNfdDataV1>(&mut file, "NormalizerNfdDataV1", &normalization::Baked, root);
    write_marker::<NormalizerNfdTablesV1>(&mut file, "NormalizerNfdTablesV1", &normalization::Baked, root);
}

fn write_marker<M>(
    output: &mut File, name: &str, provider: &impl DataProvider<M>, request: DataRequest<'_>,
) where
    M: DataMarker,
    <M::DataStruct as Yokeable<'static>>::Output: Bake,
{
    write_provider(output, name, provider, request, None)
}

fn write_provider<M>(
    output: &mut File, name: &str, provider: &impl DataProvider<M>, request: DataRequest<'_>,
    root: Option<DataRequest<'_>>,
) where
    M: DataMarker,
    <M::DataStruct as Yokeable<'static>>::Output: Bake,
{
    let bake = |request| match provider.load(request) {
        Ok(response) => {
            let data = response.payload.get_static().expect("ICU4X supplies static tables");
            let baked = data.bake(&CrateEnv::default());
            format!("const DATA: &<{name} as DynamicDataMarker>::DataStruct = &{baked};
                Ok(DataResponse {{ metadata: Default::default(), payload: DataPayload::from_static_ref(DATA) }})")
        }
        Err(error) if error.kind == DataErrorKind::IdentifierNotFound => {
            format!("Err(DataErrorKind::IdentifierNotFound.with_req({name}::INFO, _request))")
        }
        Err(error) => panic!("cannot bake {name}: {error}"),
    };
    let body = bake(request);
    let body = match root {
        Some(root) => {
            let root = bake(root);
            format!("if _request.id.locale.is_unknown() {{ {root} }} else {{ {body} }}")
        }
        None => body,
    };
    writeln!(output, "impl DataProvider<{name}> for GuestData {{
        fn load(&self, _request: DataRequest<'_>) -> Result<DataResponse<{name}>, DataError> {{
            {body}
        }}
    }}").unwrap();
}
