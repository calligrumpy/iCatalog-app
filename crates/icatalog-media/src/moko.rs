//! Saved PNG in the observed Moko v1 document (manifest version 25).
//! See `docs/moko-format.md`. Never open tile packs or resolve document paths.
pub use crate::zip_preview::SavedPng as MokoPreview;
use crate::{zip_preview, MediaError, Result};
use serde::{de, Deserialize};

const MAX_MANIFEST: u64 = 1024 * 1024;
const PNG: &str = "preview.png";

#[derive(Deserialize)]
struct Manifest {
    app: String,
    version: u32,
    codec: String,
    w: u32,
    h: u32,
    #[serde(deserialize_with = "object")]
    preview: Preview,
}

#[derive(Deserialize)]
struct Preview {
    file: String,
    w: u32,
    h: u32,
}

// Serde also accepts positional arrays for structs. Require named fields
// at both levels, skipping unrelated activity and layer data without a DOM.
fn object<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    D: de::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Object<T> {
        type Value = T;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a JSON object")
        }
        fn visit_map<M: de::MapAccess<'de>>(self, map: M) -> std::result::Result<T, M::Error> {
            T::deserialize(de::value::MapAccessDeserializer::new(map))
        }
    }
    deserializer.deserialize_map(Object(std::marker::PhantomData))
}

fn geometry(bytes: &[u8]) -> Result<zip_preview::Geometry> {
    let mut json = serde_json::Deserializer::from_slice(bytes);
    let manifest: Manifest = object(&mut json)
        .and_then(|value| json.end().map(|()| value))
        .map_err(|e| MediaError::Decode(format!("invalid Moko manifest.json: {e}")))?;
    if manifest.app != "mokobrush" || manifest.version != 25 || manifest.codec != "native-half-v3" {
        return Err(MediaError::Decode(
            "unsupported Moko application, version or codec".into(),
        ));
    }
    if manifest.preview.file != PNG {
        return Err(MediaError::Decode(
            "expected Moko preview.png at archive root".into(),
        ));
    }
    Ok(zip_preview::Geometry {
        canvas: (manifest.w, manifest.h),
        preview: Some((manifest.preview.w, manifest.preview.h)),
    })
}

/// Extract the original saved PNG after ZIP, manifest and PNG geometry checks.
/// Callers displaying pixels must fully decode it, as the media adapter does.
pub fn extract_preview(bytes: &[u8]) -> Result<MokoPreview> {
    zip_preview::extract(bytes, "manifest.json", MAX_MANIFEST, PNG, geometry)
}
