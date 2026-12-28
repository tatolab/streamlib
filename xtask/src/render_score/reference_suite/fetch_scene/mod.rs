// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo xtask render-score-fetch-scene <name>` — one reference-suite scene, fetched on
//! demand.
//!
//! It downloads each archive the suite lists for the scene, checks its SHA-256, unpacks it into
//! `target/reference-scenes/<name>/` and writes the wrapper `<name>.usda` there: a stage Y up in
//! meters whose `/Set` references the scene, turned and scaled into that frame, beside a dome
//! light and the camera `/Set/Shot` at the scene's first shot. The scene is never committed.

use std::fmt::Write as _;
use std::io::{BufReader, Read as _};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};
use clap::Args;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{ReferenceSuite, SuiteScene, SuiteShot, fetched_scene_directory};

/// The file in a fetched scene's directory naming the archives unpacked into it, so a later
/// fetch of the same archives unpacks nothing.
const UNPACKED_RECORD: &str = ".unpacked-archives";

#[derive(Args)]
pub struct RenderScoreFetchSceneArguments {
    /// The scene's name in the suite.
    name: String,
    /// The suite manifest. Defaults to `scripts/render_reference_suite.json`.
    #[arg(long)]
    suite: Option<PathBuf>,
}

/// One archive a fetch downloads and unpacks.
#[derive(Debug, Clone, Deserialize)]
pub struct FetchedArchive {
    pub url: String,
    pub sha256: String,
    /// The parts the archive is published in, joined in order, when it is too big to publish
    /// whole; `url` then only names it.
    #[serde(default)]
    pub parts: Vec<ArchivePart>,
    /// Where under the scene's directory it unpacks; the directory itself when empty.
    #[serde(default)]
    pub into: String,
    /// Drop each member's first path component, the folder an archive of a repository puts
    /// everything in.
    #[serde(default)]
    pub strip_leading_directory: bool,
}

/// One part of an archive published in parts.
#[derive(Debug, Clone, Deserialize)]
pub struct ArchivePart {
    pub url: String,
    pub sha256: String,
}

/// How a fetched scene is wrapped: what the wrapper references, the frame it turns the scene
/// into, the light it adds and the camera it frames it with.
#[derive(Debug, Clone, Deserialize)]
pub struct SceneWrap {
    /// The scene's USD, from the scene's directory.
    pub entry: String,
    /// The prim the wrapper references; the layer's default prim when absent.
    #[serde(default)]
    pub prim: Option<String>,
    /// The scene's own up axis, `Y` or `Z`; a `Z` scene is turned a quarter about X.
    pub up_axis: String,
    /// The scene's own meters per unit, which the wrapper scales it by.
    pub meters_per_unit: f64,
    /// The prims right under the scene's own that the wrapper hides: a scene's own cameras, since
    /// Scene Render draws through the first camera it finds that is not hidden.
    #[serde(default)]
    pub hidden: Vec<String>,
    #[serde(default)]
    pub environment: Option<WrapEnvironment>,
    pub camera: WrapCamera,
}

/// A dome light showing a picture: one from the tree, copied beside the wrapper, or one the
/// scene's archives bring.
#[derive(Debug, Clone, Deserialize)]
pub struct WrapEnvironment {
    /// The picture, from the repository root, or from the scene's directory when `in_scene`.
    pub texture: String,
    pub intensity: f64,
    #[serde(default)]
    pub in_scene: bool,
}

impl WrapEnvironment {
    /// The picture's path from the wrapper.
    fn path_from_the_wrapper(&self) -> Result<&str> {
        if self.in_scene {
            Ok(&self.texture)
        } else {
            file_name_of(&self.texture)
        }
    }
}

/// The wrapper camera's lens, in millimeters, and its clipping range in meters.
#[derive(Debug, Clone, Deserialize)]
pub struct WrapCamera {
    pub focal_length: f64,
    pub horizontal_aperture: f64,
    pub vertical_aperture: f64,
    pub clipping_range: [f64; 2],
}

pub fn run(arguments: RenderScoreFetchSceneArguments) -> Result<()> {
    let repository_root = crate::workspace_root()?;
    let suite_path = arguments
        .suite
        .unwrap_or_else(|| repository_root.join(super::DEFAULT_SUITE_MANIFEST));
    let suite = ReferenceSuite::read(&suite_path)?;
    let scene = suite.scene(&arguments.name)?;
    let wrapper = fetch_the_scene(&repository_root, scene)?;
    println!("{}: {}", scene.name, wrapper.display());
    println!(
        "{} — {}. {} ({})",
        scene.credit.title, scene.credit.notice, scene.credit.license, scene.credit.source
    );
    Ok(())
}

/// Fetch `scene` into its directory and write its wrapper; answers the wrapper's path.
pub fn fetch_the_scene(repository_root: &Path, scene: &SuiteScene) -> Result<PathBuf> {
    let wrap = scene.wrap.as_ref().with_context(|| {
        format!(
            "{} is in the tree at {}, so there is nothing to fetch",
            scene.name,
            scene
                .scene
                .as_deref()
                .unwrap_or("its reference script's path")
        )
    })?;
    let directory = fetched_scene_directory(repository_root, &scene.name);
    let downloads = directory.with_file_name("downloads");
    std::fs::create_dir_all(&downloads)
        .with_context(|| format!("creating {}", downloads.display()))?;
    let record_path = directory.join(UNPACKED_RECORD);
    let wanted_record = unpacked_record(&scene.fetch);
    let already_unpacked =
        std::fs::read_to_string(&record_path).is_ok_and(|unpacked| unpacked == wanted_record);
    if !already_unpacked {
        if directory.exists() {
            std::fs::remove_dir_all(&directory)
                .with_context(|| format!("clearing {}", directory.display()))?;
        }
        for archive in &scene.fetch {
            let downloaded = download_checked(archive, &downloads)?;
            unpack(&downloaded, archive, &directory.join(&archive.into))?;
        }
        std::fs::write(&record_path, &wanted_record)
            .with_context(|| format!("writing {}", record_path.display()))?;
    }
    if let Some(environment) = wrap
        .environment
        .as_ref()
        .filter(|environment| !environment.in_scene)
    {
        let texture = repository_root.join(&environment.texture);
        let copy = directory.join(file_name_of(&environment.texture)?);
        std::fs::copy(&texture, &copy)
            .with_context(|| format!("copying {} to {}", texture.display(), copy.display()))?;
    }
    let entry = directory.join(&wrap.entry);
    anyhow::ensure!(
        entry.is_file(),
        "{}'s archives hold no {} to wrap",
        scene.name,
        wrap.entry
    );
    let wrapper = directory.join(format!("{}.usda", scene.name));
    std::fs::write(&wrapper, wrapper_layer(scene, wrap)?)
        .with_context(|| format!("writing {}", wrapper.display()))?;
    Ok(wrapper)
}

/// What the scene's directory records once `archives` are unpacked into it: each archive's
/// SHA-256 with where it goes and whether its leading directory is stripped, so a change to
/// any of them unpacks the archives again.
fn unpacked_record(archives: &[FetchedArchive]) -> String {
    archives
        .iter()
        .map(|archive| {
            format!(
                "{} into {:?} strip_leading_directory {}\n",
                archive.sha256, archive.into, archive.strip_leading_directory
            )
        })
        .collect()
}

/// The archive's local copy under `downloads`, downloaded when it is missing or its bytes do
/// not hash to the suite's SHA-256.
fn download_checked(archive: &FetchedArchive, downloads: &Path) -> Result<PathBuf> {
    let local_path = downloads.join(format!(
        "{}-{}",
        archive.sha256.get(..12).unwrap_or(&archive.sha256),
        file_name_of(&archive.url)?
    ));
    if local_path.is_file() && sha256_of_file(&local_path)?.eq_ignore_ascii_case(&archive.sha256) {
        return Ok(local_path);
    }
    let partial_path = local_path.with_extension("partial");
    if archive.parts.is_empty() {
        curl(&archive.url, &partial_path)?;
    } else {
        let mut joined = std::fs::File::create(&partial_path)
            .with_context(|| format!("creating {}", partial_path.display()))?;
        for part in &archive.parts {
            let part_path = local_path.with_extension("part");
            curl(&part.url, &part_path)?;
            ensure_it_hashes_to(&part_path, &part.sha256, &part.url)?;
            let mut part_file = std::fs::File::open(&part_path)
                .with_context(|| format!("opening {}", part_path.display()))?;
            std::io::copy(&mut part_file, &mut joined)
                .with_context(|| format!("joining {} onto {}", part.url, partial_path.display()))?;
            std::fs::remove_file(&part_path)
                .with_context(|| format!("removing {}", part_path.display()))?;
        }
    }
    ensure_it_hashes_to(&partial_path, &archive.sha256, &archive.url)?;
    std::fs::rename(&partial_path, &local_path)
        .with_context(|| format!("moving the download to {}", local_path.display()))?;
    Ok(local_path)
}

fn curl(url: &str, to: &Path) -> Result<()> {
    println!("downloading {url}");
    let status = std::process::Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--retry",
            "3",
            "--output",
        ])
        .arg(to)
        .arg(url)
        .status()
        .context("running curl")?;
    anyhow::ensure!(status.success(), "curl could not download {url} ({status})");
    Ok(())
}

fn ensure_it_hashes_to(path: &Path, sha256: &str, what: &str) -> Result<()> {
    let found = sha256_of_file(path)?;
    anyhow::ensure!(
        found.eq_ignore_ascii_case(sha256),
        "{what} hashes to {found}, not the suite's SHA-256 {sha256}"
    );
    Ok(())
}

fn unpack(zip_path: &Path, archive: &FetchedArchive, into: &Path) -> Result<()> {
    let zip_file =
        std::fs::File::open(zip_path).with_context(|| format!("opening {}", zip_path.display()))?;
    let mut members = zip::ZipArchive::new(BufReader::new(zip_file))
        .with_context(|| format!("{} is not a zip archive", zip_path.display()))?;
    for index in 0..members.len() {
        let mut member = members.by_index(index)?;
        let Some(enclosed) = member.enclosed_name() else {
            anyhow::bail!(
                "{} holds a member that reaches outside it: {:?}",
                zip_path.display(),
                member.name()
            );
        };
        let Some(relative) = member_path(&enclosed, archive.strip_leading_directory) else {
            continue;
        };
        let target = into.join(relative);
        if member.is_dir() {
            std::fs::create_dir_all(&target)
                .with_context(|| format!("creating {}", target.display()))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let mut written = std::fs::File::create(&target)
            .with_context(|| format!("creating {}", target.display()))?;
        std::io::copy(&mut member, &mut written)
            .with_context(|| format!("unpacking {}", target.display()))?;
    }
    Ok(())
}

/// Where a member at `enclosed` lands under the unpack directory: `None` for the leading
/// directory itself when it is stripped.
pub fn member_path(enclosed: &Path, strip_leading_directory: bool) -> Option<PathBuf> {
    let mut components = enclosed
        .components()
        .filter(|component| matches!(component, Component::Normal(_)));
    if strip_leading_directory {
        components.next();
    }
    let relative: PathBuf = components.collect();
    (!relative.as_os_str().is_empty()).then_some(relative)
}

/// The wrapper layer for `scene`: `/Set` in a stage Y up in meters, referencing the scene turned
/// and scaled into it, with its dome light and the camera at its first shot.
pub fn wrapper_layer(scene: &SuiteScene, wrap: &SceneWrap) -> Result<String> {
    let first_shot = scene
        .shots
        .first()
        .with_context(|| format!("{} has no shot to put the camera at", scene.name))?;
    let turn_x = match wrap.up_axis.as_str() {
        "Y" => 0.0,
        "Z" => -90.0,
        other => anyhow::bail!("{}'s up axis is {other:?}, neither Y nor Z", scene.name),
    };
    anyhow::ensure!(
        wrap.meters_per_unit > 0.0,
        "{}'s meters per unit is {}, which scales nothing",
        scene.name,
        wrap.meters_per_unit
    );
    let reference = match &wrap.prim {
        Some(prim) => format!("@./{}@<{prim}>", wrap.entry),
        None => format!("@./{}@", wrap.entry),
    };
    let scale = wrap.meters_per_unit;
    let mut layer = String::new();
    writeln!(layer, "#usda 1.0")?;
    writeln!(layer, "(")?;
    writeln!(layer, "    defaultPrim = \"Set\"")?;
    writeln!(
        layer,
        "    doc = \"{} for Tatolab's reference suite: {}. {}. {}. Written by `cargo xtask render-score-fetch-scene {}`.\"",
        usd_string(&scene.credit.title),
        usd_string(&scene.kind),
        usd_string(&scene.credit.notice),
        usd_string(&scene.credit.license),
        scene.name
    )?;
    writeln!(layer, "    metersPerUnit = 1")?;
    writeln!(layer, "    upAxis = \"Y\"")?;
    writeln!(layer, ")")?;
    writeln!(layer)?;
    writeln!(layer, "def Xform \"Set\"")?;
    writeln!(layer, "{{")?;
    writeln!(layer, "    def Xform \"Scene\" (")?;
    writeln!(layer, "        prepend references = {reference}")?;
    writeln!(layer, "    )")?;
    writeln!(layer, "    {{")?;
    writeln!(
        layer,
        "        float3 xformOp:rotateXYZ = ({turn_x:?}, 0, 0)"
    )?;
    writeln!(
        layer,
        "        float3 xformOp:scale = ({scale:?}, {scale:?}, {scale:?})"
    )?;
    writeln!(
        layer,
        "        uniform token[] xformOpOrder = [\"xformOp:rotateXYZ\", \"xformOp:scale\"]"
    )?;
    for name in &wrap.hidden {
        writeln!(layer, "        over \"{}\"", usd_string(name))?;
        writeln!(layer, "        {{")?;
        writeln!(layer, "            token visibility = \"invisible\"")?;
        writeln!(layer, "        }}")?;
    }
    writeln!(layer, "    }}")?;
    if let Some(environment) = &wrap.environment {
        writeln!(layer, "    def DomeLight \"Environment\"")?;
        writeln!(layer, "    {{")?;
        writeln!(
            layer,
            "        float inputs:intensity = {:?}",
            environment.intensity
        )?;
        writeln!(
            layer,
            "        asset inputs:texture:file = @./{}@",
            environment.path_from_the_wrapper()?
        )?;
        writeln!(layer, "    }}")?;
    }
    let camera = &wrap.camera;
    writeln!(layer, "    def Camera \"Shot\"")?;
    writeln!(layer, "    {{")?;
    writeln!(
        layer,
        "        float focalLength = {:?}",
        first_shot.focal_length_mm.unwrap_or(camera.focal_length)
    )?;
    writeln!(
        layer,
        "        float horizontalAperture = {:?}",
        camera.horizontal_aperture
    )?;
    writeln!(
        layer,
        "        float verticalAperture = {:?}",
        camera.vertical_aperture
    )?;
    writeln!(
        layer,
        "        float2 clippingRange = ({:?}, {:?})",
        camera.clipping_range[0], camera.clipping_range[1]
    )?;
    write_camera_pose(&mut layer, first_shot)?;
    writeln!(layer, "    }}")?;
    writeln!(layer, "}}")?;
    Ok(layer)
}

fn write_camera_pose(layer: &mut String, shot: &SuiteShot) -> Result<()> {
    let [x, y, z] = shot.translate;
    let [rx, ry, rz] = shot.rotate_xyz_degrees;
    writeln!(
        layer,
        "        double3 xformOp:translate = ({x:?}, {y:?}, {z:?})"
    )?;
    writeln!(
        layer,
        "        float3 xformOp:rotateXYZ = ({rx:?}, {ry:?}, {rz:?})"
    )?;
    writeln!(
        layer,
        "        uniform token[] xformOpOrder = [\"xformOp:translate\", \"xformOp:rotateXYZ\"]"
    )?;
    Ok(())
}

/// `text` as it may stand inside a USD double-quoted string.
fn usd_string(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn file_name_of(path_or_url: &str) -> Result<&str> {
    path_or_url
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .with_context(|| format!("{path_or_url} names no file"))
}

fn sha256_of_file(path: &Path) -> Result<String> {
    let mut file = BufReader::new(
        std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?,
    );
    let mut digest = Sha256::new();
    let mut block = vec![0_u8; 1 << 20];
    loop {
        let read = file
            .read(&mut block)
            .with_context(|| format!("reading {}", path.display()))?;
        if read == 0 {
            break;
        }
        digest.update(&block[..read]);
    }
    Ok(digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

#[cfg(test)]
mod tests;
