//! Puppet warp: a picture cut into a mesh whose corners hang from a skeleton of bones, and the
//! animations that move those bones. Wallpaper Engine keeps it all in one `.mdl` file: the mesh
//! (`MDLV`), the skeleton (`MDLS`) and the animations (`MDLA`), each in versions of their own.
//! This reads the versions the scenes here use; the layout was worked out from those files.

mod pose;

use std::collections::HashMap;

use crate::Error;

pub use pose::{Pose, Posed};

/// The most corners and triangles a mesh may have, and bones a skeleton.
const CORNERS: usize = 1 << 20;
const TRIANGLES: usize = 1 << 21;
const BONES: usize = 256;
/// The most frames an animation may hold for each bone.
const FRAMES: usize = 1 << 16;

/// What a corner carries, by the bits of its mesh's flags.
const POSITION: u32 = 1;
const NORMAL: u32 = 2;
const TANGENT: u32 = 4;
const TEXCOORD: u32 = 8;
const SKIN: u32 = 0x0180_0000;

#[derive(Clone, Debug, PartialEq)]
pub struct Puppet {
    pub corners: Vec<Corner>,
    pub triangles: Vec<[u16; 3]>,
    /// In order, each after its parent.
    pub bones: Vec<Bone>,
    pub animations: Vec<Animation>,
    pub attachments: HashMap<String, [f32; 2]>,
    pub(crate) planar_extension: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// In the picture's pixels from its middle, y up.
    pub position: [f32; 2],
    /// Where in the picture it shows, 0 to 1 from its top left.
    pub uv: [f32; 2],
    pub bones: [u8; 4],
    pub weights: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bone {
    pub parent: Option<usize>,
    /// Where it sits from its parent when nothing moves it.
    pub rest: Pose,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub id: u32,
    pub fps: f32,
    /// How many frames it runs; each bone holds one more, the first again for a loop.
    pub frames: usize,
    pub mode: Mode,
    /// Each bone's pose in each frame, in the skeleton's order.
    pub tracks: Vec<Vec<Pose>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Loop,
    /// Forwards, then backwards.
    Mirror,
    /// Once, then holding its last frame.
    Single,
}

impl Puppet {
    pub fn parse(bytes: &[u8]) -> Result<Puppet, Error> {
        Self::parse_inner(bytes, false)
    }

    pub fn parse_best_effort(bytes: &[u8]) -> Result<Puppet, Error> {
        Self::parse_inner(bytes, true)
    }

    fn parse_inner(bytes: &[u8], best_effort: bool) -> Result<Puppet, Error> {
        let mut read = Reader { bytes, at: 0 };
        let version = read.version(b"MDLV")?;
        // Flags, then two counts nothing here needs.
        read.skip(12)?;
        read.text()?;
        let flags = match version {
            13 => {
                read.skip(4)?;
                POSITION | TEXCOORD | SKIN
            }
            14..=18 => {
                read.skip(4)?;
                read.u32()?
            }
            19..=23 => {
                read.skip(28)?;
                read.u32()?
            }
            _ => return Err(refuse("a puppet mesh version")),
        };
        if flags & (POSITION | TEXCOORD) != POSITION | TEXCOORD
            || flags & !(POSITION | NORMAL | TANGENT | TEXCOORD | SKIN) != 0
        {
            return Err(refuse("puppet corners laid out another way"));
        }
        let skinned = flags & SKIN == SKIN;
        let stride = 12
            + if flags & NORMAL != 0 { 12 } else { 0 }
            + if flags & TANGENT != 0 { 16 } else { 0 }
            + if skinned { 32 } else { 0 }
            + 8;
        let size = read.u32()? as usize;
        if !size.is_multiple_of(stride) || size / stride > CORNERS {
            return Err(refuse("a puppet mesh of the wrong size"));
        }
        if size > read.remaining() {
            return Err(Error::Format("a puppet model cut short".into()));
        }
        let mut corners = Vec::with_capacity(size / stride);
        let mut base_planar = true;
        for _ in 0..size / stride {
            let [x, y, z] = read.floats()?;
            base_planar &= z == 0.0;
            read.skip(stride - 12 - 8 - if skinned { 32 } else { 0 })?;
            let (bones, weights) = if skinned {
                let ids: [u32; 4] = [read.u32()?, read.u32()?, read.u32()?, read.u32()?];
                (ids.map(|id| id.min(255) as u8), read.floats()?)
            } else {
                ([0; 4], [0.0; 4])
            };
            corners.push(Corner {
                position: [x, y],
                uv: read.floats()?,
                bones,
                weights,
            });
        }
        let size = read.u32()? as usize;
        if !size.is_multiple_of(6) || size / 6 > TRIANGLES {
            return Err(refuse("a puppet mesh of the wrong size"));
        }
        if size > read.remaining() {
            return Err(Error::Format("a puppet model cut short".into()));
        }
        let mut triangles = Vec::with_capacity(size / 6);
        for _ in 0..size / 6 {
            let triangle = [read.u16()?, read.u16()?, read.u16()?];
            if triangle.iter().any(|&at| usize::from(at) >= corners.len()) {
                return Err(refuse("a puppet triangle past its corners"));
            }
            triangles.push(triangle);
        }
        if !skinned {
            return Ok(Puppet {
                corners,
                triangles,
                bones: Vec::new(),
                animations: Vec::new(),
                attachments: HashMap::new(),
                planar_extension: false,
            });
        }
        let extended_skeleton = match version {
            21 if !read.has_prefix(b"MDLS") => Some(3),
            23 if !read.has_prefix(b"MDLS") => Some(4),
            _ => None,
        };
        let extension_bones = if let Some(skeleton_version) = extended_skeleton {
            if !base_planar {
                return Err(refuse("a puppet mesh with nonplanar vertices"));
            }
            match read_planar_extensions(
                &mut read,
                corners.len(),
                triangles.len() * 3,
                version,
                best_effort,
            ) {
                Ok(bones) => Some((bones, skeleton_version)),
                Err(_) if best_effort => {
                    let offset = read.bytes[read.at..]
                        .windows(4)
                        .position(|window| window == b"MDLS")
                        .ok_or_else(|| refuse("a puppet mesh extension"))?;
                    read.at += offset;
                    Some((0, skeleton_version))
                }
                Err(err) => return Err(err),
            }
        } else {
            None
        };
        let has_mesh_extension = extension_bones.is_some();
        let bones = skeleton(&mut read, extension_bones, best_effort)?;
        if corners.iter().any(|corner| {
            corner
                .bones
                .iter()
                .any(|&bone| usize::from(bone) >= bones.len())
        }) {
            return Err(refuse("a puppet corner on a bone it doesn't have"));
        }
        let attachments = if read.has_prefix(b"MDAT") {
            read_attachments(&mut read, &bones)?
        } else {
            HashMap::new()
        };
        let animations = if has_mesh_extension || read.at < bytes.len() {
            match animations(&mut read, bones.len(), has_mesh_extension, best_effort) {
                Ok(anims) => anims,
                Err(_) if best_effort => Vec::new(),
                Err(err) => return Err(err),
            }
        } else {
            Vec::new()
        };
        Ok(Puppet {
            corners,
            triangles,
            bones,
            animations,
            attachments,
            planar_extension: has_mesh_extension,
        })
    }

    /// Best-effort extraction of `MDAT` bone attachment rest offsets in parent-local pixels.
    /// Works even when optional animation/editor sections later in the `.mdl` fail strict checks.
    pub fn parse_attachments(bytes: &[u8]) -> HashMap<String, [f32; 2]> {
        if let Ok(puppet) = Self::parse_best_effort(bytes) {
            return puppet.attachments;
        }
        let Some(mdls_pos) = bytes.windows(4).position(|window| window == b"MDLS") else {
            return HashMap::new();
        };
        let mut read = Reader {
            bytes,
            at: mdls_pos,
        };
        let Ok(bones) = skeleton_lenient(&mut read) else {
            return HashMap::new();
        };
        if !read.has_prefix(b"MDAT") {
            return HashMap::new();
        }
        read_attachments(&mut read, &bones).unwrap_or_default()
    }
}

fn read_attachments(
    read: &mut Reader,
    bones: &[Bone],
) -> Result<HashMap<String, [f32; 2]>, Error> {
    let version = read.version(b"MDAT")?;
    if version != 1 {
        return Err(refuse("a puppet attachment version"));
    }
    let end = read.u32()? as usize;
    if end < read.at || end > read.bytes.len() {
        return Err(refuse("a puppet attachment section of the wrong size"));
    }
    let count = read.u16()? as usize;
    if count.saturating_mul(68) > read.remaining() {
        return Err(Error::Format("a puppet model cut short".into()));
    }
    let world_bones = Pose::compose_world(bones);
    let mut attachments = HashMap::with_capacity(count);
    for _ in 0..count {
        let bone_idx = read.u16()? as usize;
        let name = read.text()?;
        let mut matrix = [0.0; 16];
        for value in &mut matrix {
            *value = read.f32()?;
        }
        if let Some(bone_world) = world_bones.get(bone_idx) {
            let local = Pose::from_matrix(&matrix);
            attachments.insert(name, bone_world.world_point(&local));
        }
    }
    read.at = end;
    Ok(attachments)
}

fn skeleton_lenient(read: &mut Reader) -> Result<Vec<Bone>, Error> {
    let version = read.version(b"MDLS")?;
    if !(1..=4).contains(&version) {
        return Err(refuse("a puppet skeleton version"));
    }
    let end = read.u32()? as usize;
    let count = read.u32()? as usize;
    if count == 0 || count > BONES {
        return Err(refuse("a puppet without bones or with too many"));
    }
    let mut bones = Vec::with_capacity(count);
    for at in 0..count {
        read.text()?;
        let _bone_flags = read.u32()?;
        let parent = match read.u32()? {
            u32::MAX => None,
            parent if (parent as usize) < at => Some(parent as usize),
            _ => return Err(refuse("a puppet bone before its parent")),
        };
        if read.u32()? != 64 {
            return Err(refuse("a puppet bone without its matrix"));
        }
        let mut matrix = [0.0; 16];
        for value in &mut matrix {
            *value = read.f32()?;
        }
        let _notes = read.text()?;
        bones.push(Bone {
            parent,
            rest: Pose::from_matrix(&matrix),
        });
    }
    if end < read.at || end > read.bytes.len() {
        return Err(refuse("a puppet skeleton of the wrong size"));
    }
    read.at = end;
    Ok(bones)
}

// Grouped MDLV21 and extended MDLV23 meshes place planar vertex data and
// fixed-size bone records before the skeleton.
fn read_planar_extensions(
    read: &mut Reader,
    corners: usize,
    indices: usize,
    version: u32,
    best_effort: bool,
) -> Result<usize, Error> {
    let present = read.take(1)?[0];
    match present {
        0 if version == 23 => (),
        1 if read.u32()? == 1 && read.u32()? as usize == corners * 12 => {
            for _ in 0..corners {
                let [_, _, z] = read.floats::<3>()?;
                if z != 0.0 {
                    return Err(refuse("a puppet mesh with nonplanar vertices"));
                }
            }
        }
        _ => return Err(refuse("a puppet mesh extension")),
    }
    if read.take(1)?[0] != 1 {
        return Err(refuse("a puppet mesh without extension bone records"));
    }
    let size = read.u32()? as usize;
    if !size.is_multiple_of(16) || size / 16 > BONES {
        return Err(refuse("a puppet mesh extension of the wrong size"));
    }
    let count = size / 16;
    if version == 21 {
        // Only one material is supported. The groups must partition all indices
        // in draw order, with one entry per bone.
        let mut seen = [false; BONES];
        let mut next = 0;
        for _ in 0..count {
            let bone = read.u32()? as usize;
            let material = read.u32()?;
            let first = read.u32()? as usize;
            let length = read.u32()? as usize;
            if bone >= count
                || seen[bone]
                || material != 0
                || first != next
                || !length.is_multiple_of(3)
                || length > indices - next
            {
                return Err(refuse("a puppet mesh with unsupported index groups"));
            }
            seen[bone] = true;
            next += length;
        }
        if next != indices {
            return Err(refuse("a puppet mesh with incomplete index groups"));
        }
    } else {
        read.skip(size)?;
        let trailer = read.u32()?;
        if trailer != 0 && !(best_effort && read.has_prefix(b"MDLS")) {
            return Err(refuse("a puppet mesh extension trailer"));
        }
    }
    Ok(count)
}

fn skeleton(
    read: &mut Reader,
    extension_bones: Option<(usize, u32)>,
    best_effort: bool,
) -> Result<Vec<Bone>, Error> {
    let extended = extension_bones.is_some();
    let version = read.version(b"MDLS")?;
    if !extension_bones.map_or_else(
        || (1..=3).contains(&version) || (best_effort && version == 4),
        |(_, expected)| version == expected,
    ) {
        return Err(refuse("a puppet skeleton version"));
    }
    // Where the skeleton ends: past its bones, older ones keep what the editor draws them with.
    let end = read.u32()? as usize;
    let count = read.u32()? as usize;
    if count == 0
        || count > BONES
        || (!best_effort && extension_bones.is_some_and(|(expected, _)| expected != count))
    {
        return Err(refuse("a puppet without bones or with too many"));
    }
    let mut bones = Vec::with_capacity(count);
    for at in 0..count {
        read.text()?;
        let bone_flags = read.u32()?;
        if extended && !best_effort && bone_flags > 1 {
            return Err(refuse("a puppet skeleton with unsupported bone flags"));
        }
        let parent = match read.u32()? {
            u32::MAX => None,
            parent if (parent as usize) < at => Some(parent as usize),
            _ => return Err(refuse("a puppet bone before its parent")),
        };
        if read.u32()? != 64 {
            return Err(refuse("a puppet bone without its matrix"));
        }
        let mut matrix = [0.0; 16];
        for value in &mut matrix {
            *value = read.f32()?;
        }
        if extended
            && !best_effort
            && ([
                matrix[2], matrix[3], matrix[6], matrix[7], matrix[8], matrix[9], matrix[11],
                matrix[14],
            ] != [0.0; 8]
                || matrix[15] != 1.0)
        {
            return Err(refuse("a puppet skeleton with nonplanar bones"));
        }
        // Extended skeletons can embed additional bone controls in this metadata.
        let notes = read.text()?;
        if extended && !best_effort && !notes.is_empty() {
            let data: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&notes)
                .map_err(|_| refuse("a puppet skeleton with unsupported bone controls"))?;
            if data.iter().any(|(key, value)| match key.as_str() {
                "a" | "lamax" | "lamin" | "rax" | "ray" | "raz" | "s" => !value.is_null(),
                "tm" => value.as_f64() != Some(100.0),
                "tp" => !(value.is_string() || value.is_null()),
                _ => true,
            }) {
                return Err(refuse("a puppet skeleton with unsupported bone controls"));
            }
        }
        bones.push(Bone {
            parent,
            rest: Pose::from_matrix(&matrix),
        });
    }
    if end < read.at || end > read.bytes.len() {
        return Err(refuse("a puppet skeleton of the wrong size"));
    }
    if extended && !best_effort && end - read.at != 14 + (count * 84) {
        return Err(refuse("a puppet skeleton extension of the wrong size"));
    }
    read.at = end;
    Ok(bones)
}

/// Reads the animations section (`MDLA`). Strict mode reads a single animation; best-effort
/// mode also reads multi-animation `MDLA0006` sections (35-byte per-animation trailer).
fn animations(
    read: &mut Reader,
    bones: usize,
    extended: bool,
    best_effort: bool,
) -> Result<Vec<Animation>, Error> {
    let version = read.version(b"MDLA")?;
    let end = read.u32()? as usize;
    let count = read.u32()? as usize;
    if extended && !best_effort && (version != 6 || count != 1) {
        return Err(refuse("a puppet animation extension"));
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let to_read = if best_effort && version == 6 {
        count.min(64)
    } else {
        1
    };
    let mut out = Vec::with_capacity(to_read);
    for idx in 0..to_read {
        let one: Result<Animation, Error> = (|| {
            let id = read.u32()?;
            let flags = read.u32()?;
            if extended && !best_effort && flags != 0 {
                return Err(refuse("a puppet animation with unsupported flags"));
            }
            read.text()?;
            let mode = match read.text()?.as_str() {
                "loop" => Mode::Loop,
                "mirror" => Mode::Mirror,
                "single" => Mode::Single,
                _ => return Err(refuse("a puppet animation that plays another way")),
            };
            let fps = read.f32()?;
            let frames = read.u32()? as usize;
            read.skip(4)?;
            if !(fps > 0.0 && fps <= 1000.0) || frames == 0 || frames >= FRAMES {
                return Err(refuse("a puppet animation without frames"));
            }
            if read.u32()? as usize != bones {
                return Err(refuse("a puppet animation for another skeleton"));
            }
            let mut tracks = Vec::with_capacity(bones);
            for _ in 0..bones {
                let flags = read.u32()?;
                if extended && !best_effort && flags != 0 {
                    return Err(refuse("a puppet animation with unsupported track flags"));
                }
                let size = read.u32()? as usize;
                if !size.is_multiple_of(36) || size / 36 == 0 || size / 36 > frames + 1 {
                    return Err(refuse("a puppet animation of the wrong size"));
                }
                if size > read.remaining() {
                    return Err(Error::Format("a puppet model cut short".into()));
                }
                let mut track = Vec::with_capacity(size / 36);
                for _ in 0..size / 36 {
                    let [x, y, z] = read.floats()?;
                    let [ax, ay, angle] = read.floats()?;
                    let [sx, sy, _] = read.floats()?;
                    if extended && !best_effort && [z, ax, ay] != [0.0; 3] {
                        return Err(refuse("a puppet animation moving out of plane"));
                    }
                    track.push(Pose {
                        position: [x, y],
                        angle,
                        scale: [sx, sy],
                    });
                }
                tracks.push(track);
            }
            Ok(Animation {
                id,
                fps,
                frames,
                mode,
                tracks,
            })
        })();
        match one {
            Ok(anim) => out.push(anim),
            Err(_) if best_effort && !out.is_empty() => break,
            Err(err) => return Err(err),
        }
        if best_effort && version == 6 {
            if idx + 1 < to_read {
                if read.at + 35 <= end {
                    read.skip(35)?;
                } else {
                    break;
                }
            }
        } else if extended {
            if end.checked_sub(read.at) != Some(35) || read.take(35)? != [0; 35] {
                return Err(refuse("a puppet animation extension trailer"));
            }
            // MDLE2 is the editor-only data after the runtime animation. Older exports
            // terminate the animation with a single zero byte instead.
            let remaining = &read.bytes[read.at..];
            if remaining != [0]
                && (read.version(b"MDLE")? != 2
                    || read.u32()? as usize != read.bytes.len().saturating_sub(1)
                    || read.bytes.last() != Some(&0))
            {
                return Err(refuse("a puppet editor extension"));
            }
        }
    }
    Ok(out)
}

fn refuse(what: &str) -> Error {
    Error::Format(format!("unsupported {what}"))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.at)
    }

    fn has_prefix(&self, bytes: &[u8]) -> bool {
        self.bytes[self.at..].starts_with(bytes)
    }

    fn take(&mut self, count: usize) -> Result<&[u8], Error> {
        let end = self
            .at
            .checked_add(count)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| Error::Format("a puppet model cut short".into()))?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn skip(&mut self, count: usize) -> Result<(), Error> {
        self.take(count).map(drop)
    }

    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(
            self.take(2)?.try_into().unwrap_or_default(),
        ))
    }

    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().unwrap_or_default(),
        ))
    }

    fn f32(&mut self) -> Result<f32, Error> {
        let value = f32::from_le_bytes(self.take(4)?.try_into().unwrap_or_default());
        if value.is_finite() {
            Ok(value)
        } else {
            Err(Error::Format("a puppet number that isn't one".into()))
        }
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N], Error> {
        let mut out = [0.0; N];
        for value in &mut out {
            *value = self.f32()?;
        }
        Ok(out)
    }

    fn text(&mut self) -> Result<String, Error> {
        let rest = &self.bytes[self.at..];
        let end = rest
            .iter()
            .position(|&byte| byte == 0)
            .filter(|end| *end <= 4096)
            .ok_or_else(|| Error::Format("a puppet name cut short".into()))?;
        let text = String::from_utf8_lossy(&rest[..end]).into_owned();
        self.at += end + 1;
        Ok(text)
    }

    /// A section's tag and four digit version, ended by a zero.
    fn version(&mut self, tag: &[u8; 4]) -> Result<u32, Error> {
        let head = self.take(9)?;
        if &head[..4] != tag || head[8] != 0 {
            return Err(refuse("a puppet model that isn't one"));
        }
        std::str::from_utf8(&head[4..8])
            .ok()
            .and_then(|digits| digits.parse().ok())
            .ok_or_else(|| refuse("a puppet model that isn't one"))
    }
}

#[cfg(test)]
mod tests;
