//! Turning prepared layers into what the renderer draws: textures uploaded once however many
//! layers use them, one program per distinct shader, and a chain for each layer with effects.

use std::collections::HashMap;
use std::sync::Arc;

use glow::HasContext;

use super::chain::{Chain, Pass};
use super::{Base, Drawn, Input, Limits, Program, Renderer, Step, Values, material, upload};
use super::upload::{Uploaded, capped_upload_bytes, reserve_within, upload_image_capped};
use crate::Error;
use crate::project::Layer;
use crate::scene::Scene;
use crate::shader::Fragment;
use crate::tex::Texture;

/// A layer where its object is now.
fn placed(
    step: Step,
    chain: Option<Chain>,
    swarm: Option<super::swarm::Swarm>,
    layer: &Layer,
    base: Base,
) -> Drawn {
    let tint_before_effects = chain.is_some() && layer.solid_fill;
    let mut drawn = Drawn {
        step,
        chain,
        swarm,
        origin: [0.0; 2],
        size: (0.0, 0.0),
        scale_z: 1.0,
        angle: 0.0,
        tint: [1.0; 4],
        tint_before_effects,
        blending: layer.blending,
        depth: layer.image.depth,
        object: layer.object,
        base,
        visible: true,
        posed: layer.image.pose(),
        words: None,
        sprite: None,
        compose: layer.compose,
        mode: layer.image.mode,
        rig: None,
    };
    drawn.pose(&layer.image.pose());
    drawn
}

/// Effect targets are at most this many pixels on a side.
const TARGET_SIDE: u32 = 4096;

pub(super) struct Builder<'a> {
    gl: &'a glow::Context,
    limits: Limits,
    textures: HashMap<*const Texture, Uploaded>,
    /// A sprite sheet's images after its first, uploaded once however many layers play it.
    sheets: HashMap<*const Texture, Vec<glow::Texture>>,
    variants: HashMap<(Option<&'a str>, &'a str), usize>,
    /// Our particle program, once a layer needs it.
    particles: Option<usize>,
    /// Our programs for layers that blend or are puppets, by mode and whether they're meshes.
    ours: HashMap<(u8, bool), usize>,
    /// The objects whose finished pictures other layers' effects read.
    pub composited: std::collections::BTreeSet<usize>,
    source_bytes: usize,
    pub allocated: usize,
}

impl<'a> Builder<'a> {
    pub fn new(gl: &'a glow::Context, limits: Limits) -> Self {
        Builder {
            gl,
            limits,
            textures: HashMap::new(),
            sheets: HashMap::new(),
            variants: HashMap::new(),
            particles: None,
            ours: HashMap::new(),
            composited: std::collections::BTreeSet::new(),
            source_bytes: 0,
            allocated: 0,
        }
    }

    /// # Safety
    /// The GL context must be current on this thread.
    pub unsafe fn layer(
        &mut self,
        renderer: &mut Renderer,
        scene: &Scene,
        layer: &'a Layer,
    ) -> Result<Drawn, Error> {
        let count = 1 + layer.secondary.len();
        if count > 8 || (layer.fragment.is_none() && count != 1) {
            return Err(Error::Format("unsupported number of layer textures".into()));
        }
        let mut bindings = 1u8;
        for input in &layer.secondary {
            if input.slot == 0 || input.slot >= 8 || bindings & (1 << input.slot) != 0 {
                return Err(Error::Format(
                    "duplicate or invalid secondary sampler slot".into(),
                ));
            }
            bindings |= 1 << input.slot;
        }
        if let Some(fragment) = &layer.fragment {
            fragment.validate_inputs(bindings)?;
        }
        let mut inputs = Vec::with_capacity(count);
        for (slot, texture) in std::iter::once((0, &layer.texture)).chain(
            layer
                .secondary
                .iter()
                .map(|input| (input.slot, &input.texture)),
        ) {
            inputs.push(unsafe { self.input(renderer, slot, texture)? });
        }
        let first = layer
            .texture
            .images
            .first()
            .and_then(|image| image.first())
            .ok_or_else(|| Error::Format("layer has no texture image".into()))?;
        let (program, constants) = match &layer.fragment {
            Some(fragment) => unsafe { self.program(renderer, fragment)? },
            None => (0, Vec::new()),
        };
        let words = layer.text.as_ref().map(|lettering| super::words::Words {
            lettering: Arc::clone(lettering),
            shown: None,
            drawn: None,
            prepared: Arc::clone(&layer.texture),
            texture: inputs[0].texture,
            bytes: super::words::bytes(&layer.texture),
        });
        let sprite = if layer.sprite {
            if layer.texture.frames.is_empty()
                || layer.texture.frames.iter().any(|f| f.image >= layer.texture.images.len())
            {
                return Err(Error::Format("sprite texture has invalid or empty frame indices".into()));
            }
            let key = Arc::as_ptr(&layer.texture);
            if !self.sheets.contains_key(&key) {
                let mut rest = Vec::new();
                for image in 1..layer.texture.images.len() {
                    rest.push(unsafe { self.image(renderer, &layer.texture, image)? });
                }
                self.sheets.insert(key, rest);
            }
            let images: Vec<glow::Texture> = std::iter::once(inputs[0].texture)
                .chain(self.sheets[&key].iter().copied())
                .collect();
            Some(super::sprite::Sprite::new(&layer.texture.frames, &images))
        } else {
            None
        };
        // A sprite sheet's picture is one of its frames; a composition layer over the whole
        // scene scales orientation-aware against `max_effect_side` so portrait scenes and 4K
        // lossless detail/recording never get crushed to a landscape 1920x1080 box.
        let picture = if layer.compose && layer.fullscreen {
            let max_long = self.limits.max_effect_side.clamp(64, TARGET_SIDE) as f32;
            let scene_long = scene.size.0.max(scene.size.1).max(1.0);
            let scale = (max_long / scene_long).min(1.0);
            (
                (scene.size.0 * scale).round().max(1.0) as u32,
                (scene.size.1 * scale).round().max(1.0) as u32,
            )
        } else {
            layer
                .texture
                .frame_size()
                .filter(|_| layer.sprite)
                .unwrap_or((layer.texture.image_width, layer.texture.image_height))
        };
        let own = Step {
            program,
            uv_max: self.textures[&Arc::as_ptr(&layer.texture)].uv_max,
            sheet: None,
            channels: first.channels.count() as i32,
            inputs,
            constants,
            power: layer.power,
        };
        if let Some(system) = &layer.particles {
            // A script or timeline that changes the count may ask for any number up to the most.
            let count = crate::scene::Target::Override("count");
            let counted = scene
                .scripts
                .iter()
                .map(|script| (script.object, &script.target))
                .chain(
                    scene
                        .animations
                        .iter()
                        .map(|animated| (animated.object, &animated.target)),
                )
                .any(|(object, target)| object == layer.object && *target == count);
            let capacity = if counted {
                crate::particles::MOST
            } else {
                system.max
            };
            return unsafe { self.particles(renderer, layer, system, own, capacity) };
        }
        // A layer whose picture others' effects read, or that composes what's under it, is
        // drawn into a target of its own too.
        // A layer that blends is too, for its picture to be mixed with what's under it.
        let puppet = layer.puppet.as_ref();
        let blends = layer.image.mode != 0;
        let custom_puppet = puppet.is_some() && own.program != 0;
        let (mut step, chain) = if layer.effects.is_empty()
            && !self.composited.contains(&layer.object)
            && !layer.compose
            && !blends
            && !custom_puppet
        {
            (own, None)
        } else {
            let max_chain_side = self.limits.max_effect_side.clamp(64, TARGET_SIDE);
            let max_pic = picture.0.max(picture.1);
            let size = if max_pic > max_chain_side {
                let r = max_chain_side as f32 / max_pic as f32;
                (
                    ((picture.0 as f32 * r).round() as u32).clamp(1, TARGET_SIDE),
                    ((picture.1 as f32 * r).round() as u32).clamp(1, TARGET_SIDE),
                )
            } else {
                (
                    picture.0.clamp(1, TARGET_SIDE),
                    picture.1.clamp(1, TARGET_SIDE),
                )
            };
            unsafe { self.chain(renderer, scene, layer, own, size)? }
        };
        let post_chain: Result<Option<super::rig::Rig>, Error> = (|| {
            if blends || puppet.is_some() {
                let mode = if blends { layer.image.mode } else { 0 };
                step.program = unsafe { self.ours(renderer, mode, puppet.is_some())? };
            }
            match puppet {
                Some(puppet) => {
                    reserve_within(&mut self.allocated, super::rig::Rig::bytes(puppet), self.limits.vram_budget_bytes)?;
                    // Use explicit scene layer size when present so upscaled `.tex` assets keep
                    // identical puppet mesh coordinates and bone deformation scale.
                    let natural = layer
                        .image
                        .size
                        .map(|(w, h)| [w, h])
                        .unwrap_or([picture.0 as f32, picture.1 as f32]);
                    let animations = &layer.image.animations;
                    Ok(Some(unsafe { super::rig::Rig::new(self.gl, puppet, animations, natural)? }))
                }
                None => Ok(None),
            }
        })();
        let rig = match post_chain {
            Ok(r) => r,
            Err(err) => {
                if let Some(c) = &chain {
                    unsafe { c.delete(self.gl) };
                }
                return Err(err);
            }
        };
        let image = &layer.image;
        let base = if layer.fullscreen {
            Base::Whole {
                scene: scene.size,
                shade: layer.shade,
            }
        } else {
            let natural = (picture.0 as f32, picture.1 as f32);
            Base::Picture {
                size: image.size.unwrap_or(natural),
                anchor: image.anchor,
                shade: layer.shade,
            }
        };
        let mut drawn = Drawn {
            words,
            sprite,
            rig,
            ..placed(step, chain, None, layer, base)
        };
        drawn.play(0.0);
        Ok(drawn)
    }

    /// A particle system's layer: its sprite texture through our particle program.
    unsafe fn particles(
        &mut self,
        renderer: &mut Renderer,
        layer: &Layer,
        system: &Arc<crate::particles::System>,
        mut step: Step,
        capacity: usize,
    ) -> Result<Drawn, Error> {
        if step.program != 0 || !layer.effects.is_empty() {
            return Err(Error::Format(
                "particles with a material of their own".into(),
            ));
        }
        step.program = match self.particles {
            Some(index) => index,
            None => {
                let program = unsafe {
                    super::program(self.gl, super::swarm::VERTEX, super::swarm::FRAGMENT)?
                };
                renderer.programs.push(program);
                let index = renderer.programs.len() - 1;
                self.particles = Some(index);
                index
            }
        };
        let instances = capacity * system.renderers.len();
        reserve_within(&mut self.allocated, super::swarm::Swarm::bytes(instances), self.limits.vram_budget_bytes)?;
        let seed = renderer.layers.len() as u64;
        let frames = &layer.texture.frames;
        let (width, height) = layer
            .texture
            .frame_size()
            .unwrap_or((layer.texture.image_width, layer.texture.image_height));
        let ratio = height as f32 / width.max(1) as f32;
        let swarm = unsafe {
            super::swarm::Swarm::new(self.gl, system, frames, step.uv_max, ratio, seed, capacity)?
        };
        let [ax, ay, _] = layer.image.angles;
        swarm.tilt.set([ax, ay]);
        if let Some(behind) = layer.leader {
            let leader = renderer
                .layers
                .len()
                .checked_sub(behind)
                .and_then(|at| renderer.layers.get(at))
                .filter(|leader| leader.object == layer.object)
                .and_then(|leader| leader.swarm.as_ref());
            let tie = layer.child.as_ref().and_then(|child| child.tie);
            match leader.zip(tie) {
                Some((leader, tie)) => swarm.follow(leader, tie),
                None => {
                    unsafe { swarm.delete(self.gl) };
                    return Err(Error::Format(
                        "a particle system following one that isn't drawn".into(),
                    ));
                }
            }
        }
        Ok(placed(
            step,
            None,
            Some(swarm),
            layer,
            Base::Particles {
                shade: layer.shade,
                child: layer.child.as_ref().map(|child| super::Offset {
                    origin: [child.origin[0], child.origin[1]],
                    scale: child.scale,
                    angle: child.angles[2],
                }),
            },
        ))
    }

    /// The layer's own step and its effect passes drawn into targets, and the step that places
    /// the result in the scene.
    unsafe fn chain(
        &mut self,
        renderer: &mut Renderer,
        scene: &Scene,
        layer: &'a Layer,
        own: Step,
        size: (u32, u32),
    ) -> Result<(Step, Option<Chain>), Error> {
        let mut steps = vec![own];
        let mut passes = Vec::with_capacity(layer.effects.len());
        // Each effect's buffers, by the effect and their place among its own.
        let mut buffers: Vec<(usize, usize, u32)> = Vec::new();
        let mut buffer = |effect: usize, wanted: crate::project::Buffer| {
            let found = buffers
                .iter()
                .position(|&(owner, at, _)| owner == effect && at == wanted.at);
            found.unwrap_or_else(|| {
                buffers.push((effect, wanted.at, wanted.scale));
                buffers.len() - 1
            })
        };
        for pass in &layer.effects {
            let provided = pass
                .reads
                .iter()
                .map(|(slot, _)| *slot)
                .chain(pass.composites.iter().map(|(slot, _)| *slot))
                .fold(0u8, |mask, slot| mask | 1 << slot);
            let mut bindings = provided | 1;
            let mut inputs = Vec::with_capacity(pass.inputs.len());
            for input in &pass.inputs {
                if input.slot >= 8 || bindings & (1 << input.slot) != 0 {
                    return Err(Error::Format("invalid effect texture slot".into()));
                }
                bindings |= 1 << input.slot;
                inputs.push(unsafe { self.input(renderer, input.slot, &input.texture)? });
            }
            pass.fragment.validate_inputs(bindings)?;
            let (program, constants) = unsafe { self.program(renderer, &pass.fragment)? };
            steps.push(Step {
                program,
                inputs,
                channels: 4,
                uv_max: [1.0; 2],
                sheet: None,
                constants,
                power: 1.0,
            });
            let reads = pass
                .reads
                .iter()
                .map(|&(slot, source)| match source {
                    crate::project::Source::Previous => (slot, None),
                    crate::project::Source::Buffer(wanted) => {
                        (slot, Some(buffer(pass.effect, wanted)))
                    }
                })
                .collect();
            // A picture of a layer that isn't there leaves its slot unbound.
            let composites = pass
                .composites
                .iter()
                .filter_map(|&(slot, id)| Some((slot, *scene.ids.get(&id)?)))
                .collect();
            passes.push(Pass {
                effect: pass.effect,
                pass: pass.pass,
                visible: pass.visible,
                keys: pass.fragment.keys.clone(),
                target: pass.target.map(|wanted| buffer(pass.effect, wanted)),
                reads,
                composites,
                unplaced: pass.fragment.unplaced,
            });
        }
        // Effects that read where the layer is on screen draw again as it moves, and those
        // that read other layers' pictures as those change.
        let reads_others = layer.compose || passes.iter().any(|pass| !pass.composites.is_empty());
        let animated = reads_others
            || steps.iter().any(|step| {
                let program = &renderer.programs[step.program];
                program
                    .frame
                    .as_ref()
                    .is_some_and(material::Frame::animated)
                    || program.unproject.is_some()
                    || program.texture_projection.is_some()
                    || program.unproject_picture.is_some()
                    || program.effect_projection.is_some()
            });
        let scales: Vec<u32> = buffers.iter().map(|&(_, _, scale)| scale).collect();
        let chain_bytes = super::chain::bytes(size, scales.iter().copied());
        let result_mip_overhead = 4usize.saturating_mul(size.0 as usize).saturating_mul(size.1 as usize) / 3;
        reserve_within(
            &mut self.allocated,
            chain_bytes.saturating_add(result_mip_overhead),
            self.limits.vram_budget_bytes,
        )?;
        let opaque = layer.blending == crate::project::Blending::Opaque;
        let chain = unsafe { Chain::new(self.gl, size, steps, passes, &scales, animated, opaque)? };
        let (width, height) = (size.0 as f32, size.1 as f32);
        let place = Step {
            program: 0,
            inputs: vec![Input {
                slot: 0,
                texture: chain.result(),
                resolution: [width, height, width, height],
            }],
            channels: 4,
            uv_max: [1.0; 2],
            sheet: None,
            constants: Vec::new(),
            power: 1.0,
        };
        Ok((place, Some(chain)))
    }

    /// # Safety
    /// The GL context must be current on this thread.
    unsafe fn input(
        &mut self,
        renderer: &mut Renderer,
        slot: u8,
        texture: &Arc<Texture>,
    ) -> Result<Input, Error> {
        let key = Arc::as_ptr(texture);
        let uploaded = match self.textures.get(&key) {
            Some(uploaded) => *uploaded,
            None => {
                let bytes = capped_upload_bytes(texture, 0, self.limits.max_texture_side)
                    .ok_or_else(|| Error::Format("texture byte count overflow".into()))?;
                reserve_within(&mut self.allocated, bytes, self.limits.vram_budget_bytes)?;
                let uploaded = unsafe { upload_image_capped(self.gl, texture, 0, self.limits.max_texture_side)? };
                renderer.textures.push(uploaded.id);
                self.textures.insert(key, uploaded);
                uploaded
            }
        };
        // Always expose true source texture dimensions to shaders so blur/water/sharpen/edge
        // kernels preserve exact Wallpaper Engine screen-space scale even under card mip caps.
        let orig_first = texture
            .images
            .first()
            .and_then(|image| image.first())
            .ok_or_else(|| Error::Format("layer has no texture image".into()))?;
        Ok(Input {
            slot,
            texture: uploaded.id,
            resolution: [
                orig_first.width as f32,
                orig_first.height as f32,
                texture.image_width.min(orig_first.width) as f32,
                texture.image_height.min(orig_first.height) as f32,
            ],
        })
    }

    /// One of an animated texture's images after its first, on the GPU for a sprite sheet's
    /// frames in it.
    ///
    /// # Safety
    /// The GL context must be current on this thread.
    unsafe fn image(
        &mut self,
        renderer: &mut Renderer,
        texture: &Texture,
        image: usize,
    ) -> Result<glow::Texture, Error> {
        let bytes = capped_upload_bytes(texture, image, self.limits.max_texture_side)
            .ok_or_else(|| Error::Format("texture byte count overflow".into()))?;
        reserve_within(&mut self.allocated, bytes, self.limits.vram_budget_bytes)?;
        let uploaded = unsafe { upload::upload_image_capped(self.gl, texture, image, self.limits.max_texture_side)? };
        renderer.textures.push(uploaded.id);
        Ok(uploaded.id)
    }

    /// Our program for layers blending in `mode`, drawn as a quad or a puppet's mesh, made
    /// once however many there are.
    ///
    /// # Safety
    /// The GL context must be current on this thread.
    unsafe fn ours(
        &mut self,
        renderer: &mut Renderer,
        mode: u8,
        mesh: bool,
    ) -> Result<usize, Error> {
        if let Some(&index) = self.ours.get(&(mode, mesh)) {
            return Ok(index);
        }
        let fragment = match mode {
            0 => super::FRAGMENT.to_owned(),
            mode => super::blend::fragment(mode),
        };
        let vertex = if mesh {
            super::rig::VERTEX
        } else {
            super::VERTEX
        };
        let program = unsafe { super::program(self.gl, vertex, &fragment)? };
        renderer.programs.push(program);
        let index = renderer.programs.len() - 1;
        self.ours.insert((mode, mesh), index);
        Ok(index)
    }

    /// The program for a fragment, shared by every fragment with the same sources, and its
    /// values with where they go in it.
    ///
    /// # Safety
    /// The GL context must be current on this thread.
    unsafe fn program(
        &mut self,
        renderer: &mut Renderer,
        fragment: &'a Fragment,
    ) -> Result<(usize, Values), Error> {
        let key = (fragment.vertex.as_deref(), fragment.source.as_str());
        let index = match self.variants.get(&key) {
            Some(index) => *index,
            None => {
                let bytes = fragment.source.len() + fragment.vertex.as_ref().map_or(0, String::len);
                if self.variants.len() >= 256
                    || bytes > (16 * 1024 * 1024usize).saturating_sub(self.source_bytes)
                {
                    return Err(Error::Format(
                        "renderer exceeds its shader program budget".into(),
                    ));
                }
                let program: Program = unsafe { material::program(self.gl, fragment)? };
                self.source_bytes += bytes;
                renderer.programs.push(program);
                let index = renderer.programs.len() - 1;
                self.variants.insert(key, index);
                index
            }
        };
        let id = renderer.programs[index].id;
        let constants = fragment
            .constants
            .iter()
            .map(|(name, value)| unsafe { (self.gl.get_uniform_location(id, name), value.clone()) })
            .collect();
        Ok((index, constants))
    }
}
