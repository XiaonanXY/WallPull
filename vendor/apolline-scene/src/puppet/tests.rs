use super::*;

fn floats(out: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
}

fn words(out: &mut Vec<u8>, values: &[u32]) {
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
}

/// A two-bone arm, the second bone 100 right of the first, and a mesh whose corners hang from
/// one bone each; its animation turns the second bone a quarter turn over a second.
fn arm() -> Vec<u8> {
    let mut out = b"MDLV0016\0".to_vec();
    words(&mut out, &[0x0180_0009, 1, 1]);
    out.extend_from_slice(b"materials/arm.json\0");
    words(&mut out, &[0, 0x0180_0009, 3 * 52]);
    for (position, bone, uv) in [
        ([0.0, 0.0], 0, [0.0, 0.0]),
        ([100.0, 0.0], 1, [0.5, 0.0]),
        ([200.0, 0.0], 1, [1.0, 1.0]),
    ] {
        floats(&mut out, &[position[0], position[1], 0.0]);
        words(&mut out, &[bone, 0, 0, 0]);
        floats(&mut out, &[1.0, 0.0, 0.0, 0.0]);
        floats(&mut out, &uv);
    }
    words(&mut out, &[6]);
    for index in [0u16, 1, 2] {
        out.extend_from_slice(&index.to_le_bytes());
    }
    let skeleton = out.len();
    out.extend_from_slice(b"MDLS0002\0");
    words(&mut out, &[0, 2]);
    for (parent, x) in [(u32::MAX, 0.0), (0, 100.0)] {
        out.push(0);
        words(&mut out, &[1, parent, 64]);
        floats(
            &mut out,
            &[
                1.0, 0., 0., 0., 0., 1.0, 0., 0., 0., 0., 1.0, 0., x, 0., 0., 1.0,
            ],
        );
        out.extend_from_slice(b"{\"tp\":null}\0");
    }
    // What the editor draws the bones with, which nothing here reads.
    out.extend_from_slice(&[0; 13]);
    let end = out.len() as u32;
    out[skeleton + 9..skeleton + 13].copy_from_slice(&end.to_le_bytes());
    out.extend_from_slice(b"MDLA0003\0");
    words(&mut out, &[0, 1, 7, 0]);
    out.extend_from_slice("Animation 1\0loop\0".as_bytes());
    floats(&mut out, &[2.0]);
    words(&mut out, &[2, 0, 2]);
    for (bone, x) in [(0, 0.0), (1, 100.0)] {
        words(&mut out, &[0, 3 * 36]);
        for frame in 0..3 {
            let angle = if bone == 1 && frame == 2 {
                std::f32::consts::FRAC_PI_2
            } else {
                0.0
            };
            floats(&mut out, &[x, 0.0, 0.0, 0.0, 0.0, angle, 1.0, 1.0, 1.0]);
        }
    }
    out.extend_from_slice(&[0; 9]);
    out
}

#[test]
fn a_puppet_reads_its_mesh_skeleton_and_animation() {
    let puppet = Puppet::parse(&arm()).unwrap();
    assert_eq!(puppet.corners.len(), 3);
    assert_eq!(puppet.corners[2].uv, [1.0, 1.0]);
    assert_eq!(puppet.triangles, [[0, 1, 2]]);
    assert_eq!(puppet.bones[1].parent, Some(0));
    assert_eq!(puppet.bones[1].rest.position, [100.0, 0.0]);
    let animation = &puppet.animations[0];
    assert_eq!(
        (animation.id, animation.frames, animation.mode),
        (7, 2, Mode::Loop)
    );
    assert!(Puppet::parse(&arm()[..200]).is_err());
}

#[test]
fn corners_move_with_the_bones_they_hang_from() {
    let puppet = Puppet::parse(&arm()).unwrap();
    let playing = Posed {
        animation: 7,
        rate: 1.0,
        blend: 1.0,
        additive: false,
    };
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-2 && (a[1] - b[1]).abs() < 1e-2;
    // At rest, and at the start, nothing has moved.
    assert_eq!(
        puppet.corners_at(&[], 0.5),
        [[0.0, 0.0], [100.0, 0.0], [200.0, 0.0]]
    );
    let start = puppet.corners_at(&[playing], 0.0);
    assert!(near(start[2], [200.0, 0.0]));
    // A second in, at frame 2, the second bone has turned a quarter: its far corner points up.
    let turned = puppet.corners_at(&[playing], 0.999_99);
    assert!(near(turned[0], [0.0, 0.0]) && near(turned[1], [100.0, 0.0]));
    assert!(near(turned[2], [100.0, 100.0]), "{:?}", turned[2]);
    // Half blended, it's turned an eighth.
    let half = puppet.corners_at(
        &[Posed {
            blend: 0.5,
            ..playing
        }],
        0.999_99,
    );
    let eighth = std::f32::consts::FRAC_PI_4;
    assert!(near(
        half[2],
        [100.0 + 100.0 * eighth.cos(), 100.0 * eighth.sin()]
    ));
    // At half the rate it's only halfway there.
    let slow = puppet.corners_at(
        &[Posed {
            rate: 0.5,
            ..playing
        }],
        0.999_99,
    );
    assert!(near(slow[2], [200.0, 0.0]) || slow[2][1] < 1.0);
}

#[test]
fn a_skeleton_of_a_version_not_worked_out_is_refused() {
    let mut bytes = arm();
    let at = bytes.windows(8).position(|w| w == b"MDLS0002").unwrap();
    bytes[at + 7] = b'4';
    assert!(Puppet::parse(&bytes).is_err());
}

fn extended_arm(z: f32) -> Vec<u8> {
    let original = arm();
    let skeleton = original
        .windows(8)
        .position(|bytes| bytes == b"MDLS0002")
        .unwrap();
    let animation = original
        .windows(8)
        .position(|bytes| bytes == b"MDLA0003")
        .unwrap();
    let name_end = original[21..].iter().position(|byte| *byte == 0).unwrap() + 22;
    let mut bytes = original[..name_end + 4].to_vec();
    bytes[4..8].copy_from_slice(b"0023");
    bytes.extend([0; 24]);
    bytes.extend(&original[name_end + 4..skeleton]);

    bytes.extend([1]);
    words(&mut bytes, &[1, 3 * 12]);
    floats(&mut bytes, &[0.0; 9]);
    bytes.extend([1]);
    words(&mut bytes, &[2 * 16]);
    bytes.extend([0; 2 * 16]);
    words(&mut bytes, &[0]);
    let skeleton_start = bytes.len();
    bytes.extend(b"MDLS0004\0");
    bytes.extend(&original[skeleton + 9..animation - 13]);
    bytes.extend([0; 14 + 2 * 84]);
    let skeleton_end = bytes.len() as u32;
    bytes[skeleton_start + 9..skeleton_start + 13].copy_from_slice(&skeleton_end.to_le_bytes());

    let animation_start = bytes.len();
    bytes.extend(b"MDLA0006\0");
    bytes.extend(&original[animation + 9..original.len() - 9]);
    let first_z = animation_start + 9 + 16 + b"Animation 1\0loop\0".len() + 16 + 8 + 8;
    bytes[first_z..first_z + 4].copy_from_slice(&z.to_le_bytes());
    bytes.extend([0; 35]);
    let animation_end = bytes.len() as u32;
    bytes[animation_start + 9..animation_start + 13].copy_from_slice(&animation_end.to_le_bytes());
    bytes.push(0);
    bytes
}

#[test]
fn an_extended_puppet_must_keep_its_animation_in_plane() {
    let puppet = Puppet::parse(&extended_arm(0.0)).unwrap();
    assert!(puppet.planar_extension);
    assert_eq!(puppet.animations[0].id, 7);
    assert!(
        Puppet::parse(&extended_arm(0.25))
            .unwrap_err()
            .to_string()
            .contains("moving out of plane")
    );
}

fn grouped_arm() -> (Vec<u8>, usize) {
    let mut bytes = extended_arm(0.0);
    let skeleton = bytes.windows(8).position(|w| w == b"MDLS0004").unwrap();
    let groups = skeleton - 4 - 2 * 16;
    let mut rows = Vec::new();
    words(&mut rows, &[0, 0, 0, 3, 1, 0, 3, 0]);
    bytes[groups..skeleton - 4].copy_from_slice(&rows);
    bytes.drain(skeleton - 4..skeleton);
    bytes[4..8].copy_from_slice(b"0021");
    let skeleton = skeleton - 4;
    let animation = bytes.windows(8).position(|w| w == b"MDLA0006").unwrap();
    bytes[skeleton + 7] = b'3';
    bytes[skeleton + 9..skeleton + 13].copy_from_slice(&(animation as u32).to_le_bytes());
    let animation_end = (bytes.len() - 1) as u32;
    bytes[animation + 9..animation + 13].copy_from_slice(&animation_end.to_le_bytes());
    (bytes, groups)
}

#[test]
fn older_planar_groups_keep_the_mesh_and_its_animation() {
    let (bytes, _) = grouped_arm();
    let puppet = Puppet::parse(&bytes).unwrap();
    assert!(puppet.planar_extension);
    assert_eq!(puppet.triangles, [[0, 1, 2]]);
    assert_eq!(puppet.animations[0].id, 7);
}

#[test]
fn older_planar_groups_must_partition_the_mesh_for_one_material() {
    let (bytes, groups) = grouped_arm();
    for (offset, value) in [(4, 1_u32), (8, 3), (12, 1), (16, 0), (28, 3)] {
        let mut invalid = bytes.clone();
        invalid[groups + offset..groups + offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(Puppet::parse(&invalid).is_err());
    }
}

#[test]
fn bone_rotation_interpolates_shortest_arc_across_pi_branch_cut() {
    let mut puppet = Puppet::parse(&arm()).unwrap();
    let rest_angle = 175.0_f32.to_radians();
    let crossed_angle = -175.0_f32.to_radians();
    puppet.bones[1].rest.angle = rest_angle;
    puppet.animations[0].tracks[1][0].angle = rest_angle;
    puppet.animations[0].tracks[1][1].angle = crossed_angle;
    puppet.animations[0].tracks[1][2].angle = rest_angle;

    let half_step = 5.0_f32.to_radians();
    let expected = [100.0 + 100.0 * half_step.cos(), 100.0 * half_step.sin()];
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-2 && (a[1] - b[1]).abs() < 1e-2;

    // Non-additive Pose::mix halfway between frame 0 (+175 deg) and frame 1 (-175 deg)
    // must turn +5 deg across pi rather than -175 deg back through 0.
    let mixed = puppet.corners_at(
        &[Posed {
            animation: 7,
            rate: 1.0,
            blend: 1.0,
            additive: false,
        }],
        0.25,
    );
    assert!(near(mixed[2], expected), "mixed={:?} expected={:?}", mixed[2], expected);

    // Additive Pose::add with blend=0.5 at frame 1 (-175 deg vs +175 deg rest) must also add +5 deg.
    let added = puppet.corners_at(
        &[Posed {
            animation: 7,
            rate: 1.0,
            blend: 0.5,
            additive: true,
        }],
        0.5,
    );
    assert!(near(added[2], expected), "added={:?} expected={:?}", added[2], expected);
}

#[test]
fn extreme_animation_rate_never_poisons_corners_with_nan() {
    let puppet = Puppet::parse(&arm()).unwrap();
    for rate in [f32::MAX, f32::INFINITY, f32::NAN, -1e30] {
        let corners = puppet.corners_at(
            &[Posed {
                animation: 7,
                rate,
                blend: 1.0,
                additive: false,
            }],
            1e20,
        );
        assert!(
            corners.iter().all(|c| c[0].is_finite() && c[1].is_finite()),
            "non-finite corners for rate={rate}: {corners:?}"
        );
    }
}

#[test]
fn truncated_mesh_rejects_huge_declared_corner_bytes_before_allocating() {
    let mut mdl = Vec::new();
    mdl.extend_from_slice(b"MDLV0019\0");
    mdl.extend_from_slice(&[0u8; 12]);
    mdl.extend_from_slice(b"m\0");
    mdl.extend_from_slice(&[0u8; 28]);
    mdl.extend_from_slice(&(super::POSITION | super::TEXCOORD).to_le_bytes());
    // 20 * 1_000_000 = 20_000_000 bytes (<= CORNERS), but 0 bytes follow.
    mdl.extend_from_slice(&(20_000_000u32).to_le_bytes());
    let err = Puppet::parse(&mdl).unwrap_err().to_string();
    assert!(err.contains("cut short"), "{err}");
}
