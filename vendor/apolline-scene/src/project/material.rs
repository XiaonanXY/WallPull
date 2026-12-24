use super::*;
use crate::shader::{Fragment, Template};
use rayon::prelude::*;
use serde_json::Map;
use sha2::{Digest, Sha256};

const AUDIO_BARS_VERTEX: &str = "shaders/workshop/3082978660/effects/Simple_Audio_Bars.vert";

#[derive(Default)]
pub(super) struct Resources {
    /// Textures by file, and by whether they were read as stills, which refuses animations.
    pub textures: HashMap<(String, bool), Result<Arc<Texture>, String>>,
    /// Package textures decoded in parallel ahead of sequential layer & budget accounting.
    predecoded: HashMap<(String, bool), Result<Arc<Texture>, String>>,
    materials: HashMap<String, Result<Material, String>>,
    source_bytes: usize,
    custom_materials: usize,
}

#[derive(Clone)]
pub(super) struct Material {
    pub names: Vec<Option<String>>,
    pub fragment: Option<Arc<Fragment>>,
    pub blending: Blending,
    /// What a plain image material multiplies the layer's brightness and alpha by.
    pub shade: [f32; 2],
    /// The power a plain image material raises its colour to after brightening it.
    pub power: f32,
    /// A plain colour with no texture, which the layer's colour and size make.
    pub solid: bool,
    /// A plain image material that plays its texture's frames in turn.
    pub sprite: bool,
    /// A composition layer: its picture is the scene drawn so far, under it.
    pub compose: bool,
    /// Its material binds a system-supplied texture (such as `$mediaThumbnail`) over a placeholder.
    pub system_texture: bool,
}

impl Project {
    pub(super) fn texture(
        &self,
        name: &str,
        resources: &mut Resources,
        remaining: &mut usize,
        still: bool,
    ) -> Result<Arc<Texture>, Error> {
        let file = texture_file(name)?;
        if let Some(cached) = resources.textures.get(&(file.clone(), still)) {
            return cached
                .as_ref()
                .map(Arc::clone)
                .map_err(|message| Error::Format(message.clone()));
        }
        let result = (|| {
            let texture = if let Some(pre) = resources.predecoded.remove(&(file.clone(), still)) {
                let arc = pre.map_err(Error::Format)?;
                let bytes: usize = arc
                    .images
                    .iter()
                    .flatten()
                    .map(|mip| mip.pixels.len())
                    .sum();
                *remaining = remaining
                    .checked_sub(bytes)
                    .ok_or_else(|| Error::Format("scene textures exceed their budget".into()))?;
                return Ok(arc);
            } else {
                match self.try_file(&file, crate::files::RESOURCE_BYTES)? {
                    Some(bytes) => {
                        let parse = if still {
                            Texture::parse_still_with_budget
                        } else {
                            Texture::parse_with_budget
                        };
                        parse(&bytes, *remaining)
                            .map_err(|error| Error::Format(format!("{file}: {error}")))?
                    }
                    None => constant_texture(&file).ok_or_else(|| {
                        Error::Format(format!("{file} isn't in the project or the assets"))
                    })?,
                }
            };
            let bytes: usize = texture
                .images
                .iter()
                .flatten()
                .map(|mip| mip.pixels.len())
                .sum();
            *remaining = remaining
                .checked_sub(bytes)
                .ok_or_else(|| Error::Format("scene textures exceed their budget".into()))?;
            Ok(Arc::new(texture))
        })()
        .map_err(|error: Error| diagnostic(error));
        let returned = result
            .as_ref()
            .map(Arc::clone)
            .map_err(|message| Error::Format(message.clone()));
        resources.textures.insert((file, still), result);
        returned
    }

    /// Pre-decodes packaged `.tex` slices referenced by visible image layers across CPU cores
    /// without altering sequential layer/puppet budget accounting in `Self::texture`.
    pub(super) fn prewarm_package_textures(
        &self,
        shown: &[(usize, &Object)],
        still: bool,
        budget_cap: usize,
        resources: &mut Resources,
    ) {
        let Some(pkg) = self.package.as_ref() else {
            return;
        };
        let mut seen = std::collections::HashSet::new();
        let mut jobs: Vec<((String, bool), &[u8])> = Vec::new();
        let mut raw_bytes_sum = 0usize;

        for (_, object) in shown {
            let Object::Image(image) = object else {
                continue;
            };
            if image.light_shafts_quad {
                continue;
            }
            let Ok(model) = self.json(&image.model) else {
                continue;
            };
            let Some(mat_name) = text(model.get("material")) else {
                continue;
            };
            if !relative(mat_name) {
                continue;
            }
            let Ok(mut mat) = self.json(mat_name) else {
                continue;
            };
            if let Some(inst) = image.instance.as_ref()
                && lay_over(&mut mat, inst).is_err()
            {
                continue;
            }
            let Some(pass) = mat
                .get("passes")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
            else {
                continue;
            };
            let is_sprite = pass
                .get("combos")
                .and_then(Value::as_object)
                .is_some_and(|c| {
                    crate::value::number(c.get("SPRITESHEET")).is_some_and(|v| v != 0.0)
                        || crate::value::number(c.get("spritesheet")).is_some_and(|v| v != 0.0)
                });
            let Some(tex_arr) = pass.get("textures").and_then(Value::as_array) else {
                continue;
            };
            let shader_name = text(pass.get("shader")).unwrap_or_default();
            let max_slots = if matches!(
                shader_name,
                "genericimage" | "genericimage2" | "genericimage3" | "genericimage4"
            ) && tex_arr.len() <= 3
            {
                1
            } else {
                8
            };
            for (slot, val) in tex_arr.iter().take(max_slots).enumerate() {
                let Some(name) = val.as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                if crate::scene::composite(name).is_some() || name.starts_with("_rt_") {
                    continue;
                }
                let Ok(file) = texture_file(name) else {
                    continue;
                };
                let slot_still = still && !(is_sprite && slot == 0);
                let key = (file, slot_still);
                if !seen.insert(key.clone()) {
                    continue;
                }
                let Some(slice) = pkg.get(&key.0) else {
                    continue;
                };
                if slice.len() > crate::files::RESOURCE_BYTES {
                    continue;
                }
                raw_bytes_sum = raw_bytes_sum.saturating_add(slice.len());
                if raw_bytes_sum > crate::files::PACKAGE_BYTES || jobs.len() >= 256 {
                    break;
                }
                jobs.push((key, slice));
            }
            if raw_bytes_sum > crate::files::PACKAGE_BYTES || jobs.len() >= 256 {
                break;
            }
        }

        if jobs.len() < 2 {
            return;
        }
        let shared_budget = std::sync::atomic::AtomicUsize::new(budget_cap);
        let single_cap = crate::MAX_TEXTURE_BYTES.min(budget_cap);
        type DecodedTexJob = ((String, bool), Result<Arc<Texture>, String>);
        let decoded: Vec<DecodedTexJob> = jobs
            .into_par_iter()
            .filter_map(|((file, slot_still), bytes)| {
                let rem = shared_budget.load(std::sync::atomic::Ordering::Relaxed);
                if rem == 0 {
                    return None;
                }
                let parse = if slot_still {
                    Texture::parse_still_with_budget
                } else {
                    Texture::parse_with_budget
                };
                match parse(bytes, single_cap) {
                    Ok(tex) => {
                        let cost: usize = tex
                            .images
                            .iter()
                            .flatten()
                            .map(|mip| mip.pixels.len())
                            .sum();
                        let mut cur = shared_budget.load(std::sync::atomic::Ordering::Relaxed);
                        loop {
                            if cur < cost {
                                return None;
                            }
                            match shared_budget.compare_exchange_weak(
                                cur,
                                cur - cost,
                                std::sync::atomic::Ordering::Relaxed,
                                std::sync::atomic::Ordering::Relaxed,
                            ) {
                                Ok(_) => break,
                                Err(actual) => cur = actual,
                            }
                        }
                        Some(((file, slot_still), Ok(Arc::new(tex))))
                    }
                    Err(_) => None,
                }
            })
            .collect();
        resources.predecoded.extend(decoded);
    }

    /// Material `name` as a layer's `instance` changes it.
    pub(super) fn instanced(
        &self,
        name: &str,
        instance: Option<&Map<String, Value>>,
        resources: &mut Resources,
    ) -> Result<Material, Error> {
        if !relative(name) {
            return Err(Error::Format(
                "material path must stay within its resource root".into(),
            ));
        }
        let key = match instance {
            Some(instance) => format!("{name}\u{0}{}", Value::Object(instance.clone())),
            None => name.to_owned(),
        };
        if let Some(cached) = resources.materials.get(&key) {
            return cached
                .as_ref()
                .cloned()
                .map_err(|message| Error::Format(message.clone()));
        }
        if resources.materials.len() >= 4096 {
            return Err(Error::Format(
                "scene exceeds 4096 material resources".into(),
            ));
        }
        let result = self
            .read_material(name, instance, resources)
            .map_err(diagnostic);
        let returned = result
            .as_ref()
            .cloned()
            .map_err(|message| Error::Format(message.clone()));
        resources.materials.insert(key, result);
        returned
    }

    fn read_material(
        &self,
        name: &str,
        instance: Option<&Map<String, Value>>,
        resources: &mut Resources,
    ) -> Result<Material, Error> {
        let mut material = self.json(name)?;
        if let Some(instance) = instance {
            lay_over(&mut material, instance)?;
        }
        if scripted(&material) {
            return Err(Error::Format(
                "a scripted material needs another renderer".into(),
            ));
        }
        let passes = material
            .get("passes")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::Format("a material without passes".into()))?;
        if passes.len() != 1 {
            return Err(Error::Format("a material needs more than one pass".into()));
        }
        let pass = &passes[0];
        let shader = match pass.get("shader") {
            None => "genericimage",
            Some(value) => text(Some(value))
                .ok_or_else(|| Error::Format("material shader must be a string".into()))?,
        };
        if let Some(field) = pass.as_object().and_then(|pass| {
            pass.keys().find(|key| {
                // Culling and depth say nothing to a flat layer drawn in order.
                !matches!(
                    key.as_str(),
                    "shader"
                        | "alphawriting"
                        | "textures"
                        | "combos"
                        | "constantshadervalues"
                        | "blending"
                        | "cullmode"
                        | "depthtest"
                        | "depthwrite"
                        | "usertextures"
                )
            })
        }) {
            return Err(Error::Format(format!(
                "unsupported material pass field {}",
                field.chars().take(160).collect::<String>()
            )));
        }
        let blending = match pass.get("blending") {
            None => Blending::Translucent,
            Some(value) => match text(Some(value))
                .ok_or_else(|| Error::Format("material blending must be a string".into()))?
            {
                "normal" | "disabled" => Blending::Opaque,
                "translucent" => Blending::Translucent,
                "additive" => Blending::Additive,
                _ => return Err(Error::Format("unsupported material blending mode".into())),
            },
        };
        let system_texture = has_system_user_texture(pass.get("usertextures"));
        self.user_textures(pass.get("usertextures"))?;
        let combos = object(pass.get("combos"), 64, 64)?;
        let constants = object(pass.get("constantshadervalues"), 128, 128)?;
        let mut names = names(pass.get("textures"))?;
        // Wallpaper Engine's plain image shaders, in their versions, draw what the built-in
        // layer shader draws when nothing varies them.
        if shader == "flat" && names.iter().all(Option::is_none) {
            if !combos.is_empty() || !constants.is_empty() {
                return Err(Error::Format(
                    "flat colour options need another renderer".into(),
                ));
            }
            return Ok(Material {
                names: Vec::new(),
                fragment: None,
                blending,
                shade: [1.0; 2],
                power: 1.0,
                solid: true,
                sprite: false,
                compose: false,
                system_texture: false,
            });
        }
        // Wallpaper Engine's composition layers: what's been drawn under them, which their
        // effects change.
        if matches!(shader, "composelayer" | "passthrough")
            && names == [Some("_rt_FullFrameBuffer".to_owned())]
            && constants.is_empty()
            && combos
                .values()
                .all(|value| crate::value::number(Some(value)) == Some(0.0))
        {
            return Ok(Material {
                names: Vec::new(),
                fragment: None,
                blending,
                shade: [1.0; 2],
                power: 1.0,
                solid: false,
                sprite: false,
                compose: true,
                system_texture: false,
            });
        }
        if matches!(
            shader,
            "genericimage" | "genericimage2" | "genericimage3" | "genericimage4"
        ) {
            let (shade, sprite, power) = plain(&combos, &constants)?;
            // Its normal and PBR maps, slots 1 and 2, are read only when lit or reflecting,
            // which `plain` refuses.
            if names.len() <= 3 {
                names.truncate(1);
            }
            if names.len() != 1 {
                return Err(Error::Format(
                    "genericimage needs exactly one texture slot".into(),
                ));
            }
            bindings(&names)?;
            return Ok(Material {
                names,
                fragment: None,
                blending,
                shade,
                power,
                solid: false,
                sprite,
                compose: false,
                system_texture,
            });
        }
        let fragment = self.custom(shader, &combos, &constants, &mut names, None, resources)?;
        Ok(Material {
            names,
            fragment: Some(fragment),
            blending,
            shade: [1.0; 2],
            power: 1.0,
            solid: false,
            sprite: false,
            compose: false,
            system_texture,
        })
    }

    /// Textures the user or the system may give in place of a material's own: album art, which
    /// a desktop without playing media doesn't have, and pictures the project's properties
    /// let the user choose, of which none chosen leaves the material's.
    pub(super) fn user_textures(&self, given: Option<&Value>) -> Result<(), Error> {
        let Some(given) = given else {
            return Ok(());
        };
        let slots = given
            .as_array()
            .filter(|slots| slots.len() <= 8)
            .ok_or_else(|| Error::Format("user textures must be at most eight slots".into()))?;
        for slot in slots {
            let chosen = match slot {
                Value::Null => continue,
                Value::Object(system) if text(system.get("type")) == Some("system") => continue,
                Value::String(property) => self
                    .values
                    .get(property)
                    .is_some_and(|value| value.as_str().is_none_or(|path| !path.is_empty())),
                _ => true,
            };
            if chosen {
                return Err(Error::Format(
                    "textures the user chose need another renderer".into(),
                ));
            }
        }
        Ok(())
    }

    /// A custom shader's program for one pass. An effect's pass has slots the chain `provides`
    /// rather than textures: the layer's picture so far, or one of its effect's buffers.
    pub(super) fn custom(
        &self,
        shader: &str,
        combos: &serde_json::Map<String, Value>,
        constants: &serde_json::Map<String, Value>,
        names: &mut Vec<Option<String>>,
        provides: Option<u8>,
        resources: &mut Resources,
    ) -> Result<Arc<Fragment>, Error> {
        if resources.custom_materials >= 256 {
            return Err(Error::Format(
                "scene exceeds 256 custom shader passes".into(),
            ));
        }
        resources.custom_materials += 1;
        let shader = shader.strip_prefix("shaders/").unwrap_or(shader);
        if shader.len() > 4078 || !relative(shader) {
            return Err(Error::Format(
                "shader resource name must stay within shaders and its path limit".into(),
            ));
        }
        let entry = if shader.ends_with(".frag") {
            shader.to_owned()
        } else {
            format!("{shader}.frag")
        };
        let vertex_entry = format!("{}.vert", entry.strip_suffix(".frag").unwrap_or(&entry));
        let load = |entry: &str, name: &str| {
            if let Some(bytes) = self.try_file(name, 256 * 1024)? {
                return std::str::from_utf8(&bytes)
                    .map(|text| Some(compatibility_source(name, text)))
                    .map_err(|_| Error::Format(format!("{name}: shader source is not UTF-8")));
            }
            Ok(compatibility_header(entry, name).map(str::to_owned))
        };
        // Every stock shader comes with a vertex shader; it's prepared with the fragment and
        // the material is refused when it can't be, rather than stood in for.
        let vertex = match self.try_file(&format!("shaders/{vertex_entry}"), 256 * 1024)? {
            Some(_) => Some(Template::load(&vertex_entry, |name| {
                load(&vertex_entry, name)
            })?),
            None => None,
        };
        let template = Template::load(&entry, |name| load(&entry, name))?;
        if let Some(provides) = provides {
            let highest = 8 - provides.leading_zeros() as usize;
            if names.len() < highest {
                names.resize(highest, None);
            }
        }
        template.fill_defaults_with_vertex(names, combos, vertex.as_ref())?;
        let mask = if let Some(provides) = provides {
            let mut mask = provides;
            for (slot, name) in names.iter_mut().enumerate() {
                if provides & (1 << slot) != 0 {
                    *name = None;
                } else if let Some(name) = name {
                    texture_file(name)?;
                    mask |= 1 << slot;
                }
            }
            mask
        } else {
            bindings(names)?
        };
        let fragment = template.prepare(combos, constants, Some(mask), vertex)?;
        fragment.validate_inputs(mask)?;
        if fragment.unplaced && provides.is_none() {
            return Err(Error::Format(
                "a vertex shader that places a_Position without the matrix".into(),
            ));
        }
        let bytes = fragment.source.len() + fragment.vertex.as_ref().map_or(0, String::len);
        if bytes > (16 * 1024 * 1024usize).saturating_sub(resources.source_bytes) {
            return Err(Error::Format("scene shader sources exceed 16 MiB".into()));
        }
        resources.source_bytes += bytes;
        Ok(Arc::new(fragment))
    }
}

fn compatibility_source(name: &str, source: &str) -> String {
    // This published vertex effect has one orphaned #endif. Match the exact
    // source (up to line endings) before correcting it, preserving line numbers.
    const SOURCE_SHA256: [u8; 32] = [
        0xb1, 0xca, 0xe4, 0xa7, 0x17, 0x34, 0x7f, 0x31, 0xb5, 0x52, 0xb7, 0x16, 0xc6, 0x4c, 0xb7,
        0x09, 0x83, 0x50, 0xac, 0xb3, 0x90, 0x7b, 0x9a, 0x71, 0x98, 0xfa, 0x86, 0x20, 0x0c, 0x1b,
        0xdc, 0x72,
    ];
    if name != AUDIO_BARS_VERTEX {
        return source.to_owned();
    }
    let mut lines: Vec<_> = source.lines().collect();
    let fingerprint: [u8; 32] = Sha256::digest(lines.join("\n")).into();
    if fingerprint == SOURCE_SHA256
        && let Some(line) = lines.get_mut(69).filter(|line| line.trim() == "#endif")
    {
        *line = "";
        return lines.join("\n");
    }
    source.to_owned()
}

fn has_system_user_texture(given: Option<&Value>) -> bool {
    given.and_then(Value::as_array).is_some_and(|slots| {
        slots.iter().any(|slot| {
            slot.as_object().and_then(|s| text(s.get("type"))) == Some("system")
        })
    })
}

fn constant_texture(file: &str) -> Option<Texture> {
    let pixel = match file {
        "materials/util/black.tex" => [0, 0, 0, 255],
        // The flow shader decodes its red and green channels around 127/255.
        "materials/util/noflow.tex" => [127, 127, 0, 255],
        _ => return None,
    };
    let mut texture = Texture::solid(1, 1);
    texture.images[0][0].pixels.copy_from_slice(&pixel);
    Some(texture)
}

// These stock effects carry their original shaders in the scene package.
// The host prelude handles their sampling and dialect. Supply the remaining math
// only for the known include names and entry points.
fn compatibility_header(entry: &str, name: &str) -> Option<&'static str> {
    match (entry, name) {
        ("effects/shake.frag" | "effects/waterwaves.frag", "shaders/common.h") => {
            Some("#define M_PI_2 6.283185307179586\n")
        }
        ("effects/waterwaves.vert", "shaders/common.h") => Some(
            "vec2 rotateVec2(vec2 v, float angle) {
                float c = cos(angle);
                float s = sin(angle);
                return vec2(c * v.x - s * v.y, s * v.x + c * v.y);
            }",
        ),
        ("effects/waterwaves.vert", "shaders/common_perspective.h") => Some(
            "mat3 squareToQuad(vec2 a, vec2 b, vec2 c, vec2 d) {
                vec2 delta = a - b + c - d;
                vec2 g = all(equal(delta, vec2(0.0)))
                    ? vec2(0.0)
                    : inverse(mat2(b - c, d - c)) * delta;
                return mat3(vec3(b - a + g.x * b, g.x),
                            vec3(d - a + g.y * d, g.y),
                            vec3(a, 1.0));
            }",
        ),
        _ => None,
    }
}

/// Wallpaper Engine's plain image shaders, in all their versions, draw what the built-in layer
/// shader draws while lighting, reflection and fog are off, and play a sprite sheet's frames.
/// Their `Brightness` and `Alpha` values come back as multipliers for the layer's own, with
/// whether the sheet plays. Older materials name combos in lower case.
fn plain(
    combos: &serde_json::Map<String, Value>,
    constants: &serde_json::Map<String, Value>,
) -> Result<([f32; 2], bool, f32), Error> {
    let mut sprite = false;
    for (name, value) in combos {
        let value = crate::value::number(Some(value));
        let quiet = match name.to_ascii_uppercase().as_str() {
            "VERSION" => true,
            "LIGHTING" | "REFLECTION" | "FOG" => value == Some(0.0),
            "SPRITESHEET" if matches!(value, Some(0.0) | Some(1.0)) => {
                sprite = value == Some(1.0);
                true
            }
            _ => false,
        };
        if !quiet {
            let name: String = name.chars().take(32).collect();
            return Err(Error::Format(format!(
                "genericimage with {name} needs another renderer"
            )));
        }
    }
    // Brightness, alpha, and the power the first version raises the colour to.
    let mut shade = [1.0, 1.0, 1.0];
    for (name, value) in constants {
        let slot = match name.as_str() {
            "Brightness" | "Bright" => 0,
            "Alpha" => 1,
            "Power" => 2,
            _ => {
                return Err(Error::Format(
                    "genericimage values other than brightness, alpha and power".into(),
                ));
            }
        };
        shade[slot] = crate::value::number(Some(value))
            .filter(|value| value.is_finite())
            .ok_or_else(|| Error::Format("genericimage values must be numbers".into()))?;
    }
    if !(0.0..=16.0).contains(&shade[2]) {
        return Err(Error::Format("a genericimage power out of range".into()));
    }
    Ok(([shade[0], shade[1]], sprite, shade[2]))
}

/// A layer's `instance` laid over its material's one pass: its combos and values added to the
/// material's, each texture it names in place of the material's in that slot, and its user
/// textures in place of the material's.
fn lay_over(material: &mut Value, instance: &Map<String, Value>) -> Result<(), Error> {
    if let Some(key) = instance.keys().find(|key| {
        !matches!(
            key.as_str(),
            "combos" | "constantshadervalues" | "id" | "textures" | "usertextures"
        )
    }) {
        let key: String = key.chars().take(64).collect();
        return Err(Error::Format(format!(
            "unsupported material instance field {key}"
        )));
    }
    let Some(Value::Object(pass)) = material
        .get_mut("passes")
        .and_then(Value::as_array_mut)
        .filter(|passes| passes.len() == 1)
        .and_then(|passes| passes.first_mut())
    else {
        return Err(Error::Format(
            "an instance of a material without one pass".into(),
        ));
    };
    for key in ["combos", "constantshadervalues"] {
        let Some(given) = instance.get(key) else {
            continue;
        };
        let given = given
            .as_object()
            .ok_or_else(|| Error::Format(format!("instance {key} must be an object")))?;
        let own = pass.entry(key).or_insert_with(|| Value::Object(Map::new()));
        let own = own
            .as_object_mut()
            .ok_or_else(|| Error::Format(format!("material {key} must be an object")))?;
        own.extend(given.clone());
    }
    if let Some(given) = instance.get("textures") {
        let given = given
            .as_array()
            .filter(|slots| slots.len() <= 8)
            .ok_or_else(|| Error::Format("instance textures must be at most eight slots".into()))?;
        let own = pass
            .entry("textures")
            .or_insert_with(|| Value::Array(Vec::new()));
        let own = own
            .as_array_mut()
            .ok_or_else(|| Error::Format("material textures must be a list".into()))?;
        for (slot, name) in given.iter().enumerate() {
            if name.is_null() {
                continue;
            }
            if own.len() <= slot {
                own.resize(slot + 1, Value::Null);
            }
            own[slot] = name.clone();
        }
    }
    if let Some(given) = instance.get("usertextures") {
        pass.insert("usertextures".into(), given.clone());
    }
    Ok(())
}

pub(super) fn object(
    value: Option<&Value>,
    count: usize,
    key_bytes: usize,
) -> Result<serde_json::Map<String, Value>, Error> {
    match value {
        None => Ok(serde_json::Map::new()),
        Some(Value::Object(object))
            if object.len() <= count && object.keys().all(|key| key.len() <= key_bytes) =>
        {
            Ok(object.clone())
        }
        Some(Value::Object(_)) => Err(Error::Format(
            "shader parameter object exceeds its key/count limits".into(),
        )),
        Some(_) => Err(Error::Format(
            "shader combos and constants must be objects".into(),
        )),
    }
}

pub(super) fn names(value: Option<&Value>) -> Result<Vec<Option<String>>, Error> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let values = value
        .as_array()
        .filter(|values| values.len() <= 8)
        .ok_or_else(|| {
            Error::Format("material textures must be an array of at most eight slots".into())
        })?;
    values
        .iter()
        .map(|value| match value {
            Value::Null => Ok(None),
            Value::String(name) if name.is_empty() => Ok(None),
            Value::String(name) => {
                // Another layer's finished picture, or the scene's under a composition layer,
                // is a name the renderer resolves, not a file.
                if crate::scene::composite(name).is_none() && name != "_rt_FullFrameBuffer" {
                    texture_file(name)?;
                }
                Ok(Some(name.clone()))
            }
            _ => Err(Error::Format(
                "material texture must be a resource name or null".into(),
            )),
        })
        .collect()
}

fn bindings(names: &[Option<String>]) -> Result<u8, Error> {
    if names.first().is_none_or(Option::is_none) {
        return Err(Error::Format(
            "image material must bind texture slot zero".into(),
        ));
    }
    let mut mask = 0;
    for (slot, name) in names.iter().enumerate() {
        if let Some(name) = name {
            texture_file(name)?;
            mask |= 1 << slot;
        }
    }
    Ok(mask)
}

fn texture_file(name: &str) -> Result<String, Error> {
    if name.starts_with("_rt_") {
        return Err(Error::Format(
            "render-target texture inputs require another renderer".into(),
        ));
    }
    if name.len() > 4082 || !relative(name) {
        return Err(Error::Format(
            "texture resource name must stay within materials and its path limit".into(),
        ));
    }
    Ok(format!("materials/{name}.tex"))
}

#[cfg(test)]
mod instance_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn standalone_stock_fallbacks_leave_other_resources_unresolved() {
        let texture = constant_texture("materials/util/noflow.tex").unwrap();
        assert_eq!(texture.images[0][0].pixels, [127, 127, 0, 255]);
        assert!(constant_texture("materials/particle/chromaticdot.tex").is_none());
        assert!(compatibility_header("effects/shake.frag", "shaders/common.h").is_some());
        assert!(compatibility_header("workshop/custom.frag", "shaders/common.h").is_none());
    }

    #[test]
    fn shader_compatibility_does_not_rewrite_unrecognized_source() {
        let invalid = "\n".repeat(69) + "#endif\n";
        assert_eq!(compatibility_source(AUDIO_BARS_VERTEX, &invalid), invalid);
        assert_eq!(
            compatibility_source("shaders/custom.vert", &invalid),
            invalid
        );
    }

    #[test]
    fn an_instance_adds_values_and_swaps_the_textures_it_names() {
        let mut material = json!({"passes": [{"shader": "genericimage2", "combos": {"VERSION": 2},
            "textures": ["util/white", "mask"]}]});
        let instance = json!({"id": 4, "combos": {"TINT": 1}, "textures": [null, "other"],
            "usertextures": [{"type": "system", "name": "$mediaThumbnail"}]});
        lay_over(&mut material, instance.as_object().unwrap()).unwrap();
        let pass = &material["passes"][0];
        assert_eq!(pass["combos"], json!({"VERSION": 2, "TINT": 1}));
        assert_eq!(pass["textures"], json!(["util/white", "other"]));
        assert_eq!(pass["usertextures"][0]["type"], "system");
        let odd = json!({"shader": "x"});
        assert!(lay_over(&mut material, odd.as_object().unwrap()).is_err());
    }
}
