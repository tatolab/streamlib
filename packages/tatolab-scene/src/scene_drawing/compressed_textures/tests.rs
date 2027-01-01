// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::Path;
use std::time::{Duration, SystemTime};

use super::kept_on_disk::{KeptOnDisk, name_of};
use super::mip_levels::each_mip_level_of;
use super::{CompressedTexture, compressed};
use crate::scene_drawing::{DrawnTexture, TextureTexels};

/// A texture of one smooth gradient, twice as steep down as across, each texel's alpha `alpha`.
fn a_texture(width: u32, height: u32, alpha: u8) -> DrawnTexture {
    let texels: Vec<u8> = (0..height)
        .flat_map(|row| (0..width).map(move |column| (column, row)))
        .flat_map(|(column, row)| {
            let along = (column * 85 / width + row * 170 / height) as u8;
            [along, 255 - along, 100 + along / 2, alpha]
        })
        .collect();
    let texels = TextureTexels::Rgba8(texels.into());
    DrawnTexture {
        path: "a texture".to_owned(),
        width,
        height,
        is_opaque: texels.are_opaque(),
        texels,
    }
}

fn the_one_compressed(texture: &DrawnTexture, kept_in: &Path) -> CompressedTexture {
    let [Some(compressed)] = &compressed(&[texture], kept_in)[..] else {
        panic!("the texture is worth compressing");
    };
    compressed.clone()
}

/// Every mip level of `compressed` decoded to RGBA texels, as a graphics card reads them.
fn decoded_levels(compressed: &CompressedTexture, width: u32, height: u32) -> Vec<Vec<u8>> {
    let mut blocks = &compressed.blocks[..];
    let (mut width, mut height) = (width as usize, height as usize);
    let mut levels = Vec::new();
    loop {
        let mut decoded = vec![0u32; width * height];
        texture2ddecoder::decode_bc7(blocks, width, height, &mut decoded).expect("BC7 blocks");
        levels.push(
            decoded
                .iter()
                .flat_map(|bgra| {
                    let [blue, green, red, alpha] = bgra.to_le_bytes();
                    [red, green, blue, alpha]
                })
                .collect(),
        );
        blocks = &blocks[width.div_ceil(4) * height.div_ceil(4) * 16..];
        if width.max(height) == 1 {
            assert!(blocks.iter().all(|byte| *byte == 0), "only filling follows");
            return levels;
        }
        (width, height) = ((width / 2).max(1), (height / 2).max(1));
    }
}

#[test]
fn every_level_of_a_texture_of_no_whole_blocks_reads_as_its_texels() {
    let kept_in = tempfile::tempdir().expect("a folder");
    for alpha in [255, 90] {
        let texture = a_texture(101, 67, alpha);
        let compressed = the_one_compressed(&texture, kept_in.path());
        assert_eq!(compressed.blocks_across, 26);
        assert_eq!(
            compressed.blocks.len(),
            26 * compressed.rows_of_blocks as usize * 16
        );
        let mut levels = Vec::new();
        each_mip_level_of(101, 67, texture.texels.as_rgba8().unwrap(), |level| {
            levels.push(level.texels.to_vec());
        });
        let decoded = decoded_levels(&compressed, 101, 67);
        assert_eq!(decoded.len(), 7);
        for (level, (texels, read)) in levels.iter().zip(&decoded).enumerate() {
            let farthest = (texels.iter().zip(read))
                .map(|(texel, read)| texel.abs_diff(*read))
                .max();
            assert!(farthest <= Some(12), "level {level} is {farthest:?} off");
        }
    }
}

/// Fail-without-fix: average 2x2 texels where a side is odd, and the picture drifts a level at a
/// time toward its first column.
#[test]
fn a_level_is_blended_as_a_linear_blit_blends_it() {
    let row: Vec<u8> = [0u8, 60, 120, 180, 240]
        .iter()
        .flat_map(|&shade| [shade; 4])
        .collect();
    let mut levels = Vec::new();
    each_mip_level_of(5, 1, &row, |level| {
        levels.push((
            level.width,
            level.height,
            level.texels.as_chunks::<4>().0.to_vec(),
        ));
    });
    // The middles of the two texels of 2.5 each lie at 0.75 and 3.25 of the five.
    assert_eq!(levels[1], (2, 1, vec![[45; 4], [195; 4]]));
    assert_eq!(levels[2], (1, 1, vec![[120; 4]]));
}

#[test]
fn floats_and_small_textures_stay_as_they_are() {
    let kept_in = tempfile::tempdir().expect("a folder");
    let small = a_texture(256, 32, 255);
    let floats = DrawnTexture {
        texels: TextureTexels::Rgba16Float(vec![0; 128 * 128 * 4].into()),
        ..a_texture(128, 128, 255)
    };
    let worth_it = a_texture(64, 64, 255);
    let all = compressed(&[&small, &floats, &worth_it], kept_in.path());
    assert_eq!(
        all.iter().map(Option::is_some).collect::<Vec<_>>(),
        [false, false, true]
    );
}

#[test]
fn a_texture_compressed_before_is_read_from_disk_unless_its_file_is_damaged() {
    let kept_in = tempfile::tempdir().expect("a folder");
    let texture = a_texture(64, 64, 255);
    let made = the_one_compressed(&texture, kept_in.path());
    let files: Vec<_> = std::fs::read_dir(kept_in.path())
        .expect("the folder")
        .map(|entry| entry.expect("a file").path())
        .collect();
    let [file] = &files[..] else {
        panic!("one file is kept, and not {files:?}");
    };

    let mut marked = std::fs::read(file).expect("the file");
    *marked.last_mut().expect("bytes") ^= 1;
    std::fs::write(file, &marked).expect("written");
    let read = the_one_compressed(&texture, kept_in.path());
    assert_ne!(read, made, "the blocks are the file's, not made again");

    std::fs::write(file, vec![0; marked.len()]).expect("written");
    assert_eq!(the_one_compressed(&texture, kept_in.path()), made);
    std::fs::write(file, &marked[..100]).expect("written");
    assert_eq!(the_one_compressed(&texture, kept_in.path()), made);

    let other = a_texture(64, 64, 254);
    assert_ne!(the_one_compressed(&other, kept_in.path()), made);
}

#[test]
fn a_folder_that_cannot_be_written_stops_nothing() {
    let holding = tempfile::tempdir().expect("a folder");
    let a_file = holding.path().join("a file, not a folder");
    std::fs::write(&a_file, "").expect("written");
    the_one_compressed(&a_texture(64, 64, 255), &a_file.join("textures"));
}

#[test]
fn the_textures_read_longest_ago_are_let_go_of_past_the_room_there_is() {
    let folder = tempfile::tempdir().expect("a folder");
    let kept = KeptOnDisk::holding_at_most(folder.path(), 300);
    let names = [1u8, 2, 3].map(|texel| name_of(1, 1, &[texel]));
    for (age, name) in [30, 20, 10].into_iter().zip(&names) {
        kept.write(name, &[7; 100]);
        let file = std::fs::read_dir(folder.path())
            .expect("the folder")
            .filter_map(Result::ok)
            .max_by_key(|entry| entry.metadata().and_then(|about| about.modified()).ok())
            .expect("the file just written");
        std::fs::File::options()
            .write(true)
            .open(file.path())
            .and_then(|file| file.set_modified(SystemTime::now() - Duration::from_secs(age)))
            .expect("made older");
    }
    // The oldest is read again, so the second is the one read longest ago.
    assert_eq!(kept.read(&names[0], 100), Some(vec![7; 100]));
    kept.let_go_of_the_longest_unread();
    let still_kept = names.map(|name| kept.read(&name, 100).is_some());
    assert_eq!(still_kept, [true, false, true]);
}
