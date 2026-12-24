// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a test build keeps its iceoryx2 domain on Unix, whose socket paths are short: inside the
//! runtime directory, reached through a symlink in `/tmp` when the root is too long for them.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::TestMachineRoot;
use crate::fnv1a_64::fnv1a_64;
use crate::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;
use crate::streamlib_runtime_directory::{
    ICEORYX2_DOMAIN_ROOT_AND_PREFIX_BUDGET_BYTES, SHARED_TEMPORARY_DIRECTORY_FOR_THE_FALLBACK,
    StreamlibRuntimeDirectoryRefusal, engine_owned_iceoryx2_prefix_for_uid,
    iceoryx2_domain_folder_inside,
};

/// Where a test build's runtime keeps its iceoryx2 domain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Iceoryx2DomainRootOfATestMachineRoot {
    /// `<root>/run/iox2`, whose socket paths fit `sun_path`.
    InsideTheRuntimeDirectory(PathBuf),
    /// `<root>/run/iox2` is too long for its socket paths, so iceoryx2 is
    /// configured with `link`, a short symlink in `/tmp` named for the root and
    /// the uid, which names `directory_it_names` (`<root>/run/iox2`).
    ShortLinkInTheSharedTemporaryDirectory {
        link: PathBuf,
        directory_it_names: PathBuf,
    },
}

impl Iceoryx2DomainRootOfATestMachineRoot {
    /// The path iceoryx2 is configured with.
    pub(crate) fn path_iceoryx2_is_configured_with(self) -> PathBuf {
        match self {
            Self::InsideTheRuntimeDirectory(root) => root,
            Self::ShortLinkInTheSharedTemporaryDirectory { link, .. } => link,
        }
    }

    /// Make the short link, where this root needs one, for `uid`.
    pub(crate) fn link_it_where_it_needs_a_link(
        &self,
        uid: u32,
    ) -> Result<(), StreamlibRuntimeDirectoryRefusal> {
        match self {
            Self::InsideTheRuntimeDirectory(_) => Ok(()),
            Self::ShortLinkInTheSharedTemporaryDirectory {
                link,
                directory_it_names,
            } => {
                link_the_short_iceoryx2_domain_root_to_its_directory(link, directory_it_names, uid)
            }
        }
    }
}

impl TestMachineRoot {
    /// Where the runtime of `uid` keeps its iceoryx2 domain under this root.
    ///
    /// Every process reading the same root under the same uid names the same
    /// link, so a runtime and its clients agree on the domain.
    pub(crate) fn iceoryx2_domain_root(&self, uid: u32) -> Iceoryx2DomainRootOfATestMachineRoot {
        let inside_the_runtime_directory = iceoryx2_domain_folder_inside(&self.runtime_directory());
        let root_and_prefix_bytes = inside_the_runtime_directory.as_os_str().len()
            + engine_owned_iceoryx2_prefix_for_uid(uid).len();
        if root_and_prefix_bytes <= ICEORYX2_DOMAIN_ROOT_AND_PREFIX_BUDGET_BYTES {
            return Iceoryx2DomainRootOfATestMachineRoot::InsideTheRuntimeDirectory(
                inside_the_runtime_directory,
            );
        }
        let root_fingerprint = fnv1a_64(self.path.as_os_str().as_encoded_bytes());
        Iceoryx2DomainRootOfATestMachineRoot::ShortLinkInTheSharedTemporaryDirectory {
            link: Path::new(SHARED_TEMPORARY_DIRECTORY_FOR_THE_FALLBACK)
                .join(format!("tl-iox2-{uid}-{root_fingerprint:016x}")),
            directory_it_names: inside_the_runtime_directory,
        }
    }
}

/// Create `directory_it_names` and the symlink `link` naming it, or accept a
/// link `uid` already made to it.
///
/// `/tmp` is shared, so whatever else stands at `link` — another user's link, a
/// link elsewhere, a file — is refused rather than followed.
fn link_the_short_iceoryx2_domain_root_to_its_directory(
    link: &Path,
    directory_it_names: &Path,
    uid: u32,
) -> Result<(), StreamlibRuntimeDirectoryRefusal> {
    let refusal =
        |what_is_wrong: String| StreamlibRuntimeDirectoryRefusal::Iceoryx2DomainRootLinkRefused {
            link: link.to_path_buf(),
            directory_it_names: directory_it_names.to_path_buf(),
            what_is_wrong,
        };
    create_an_owner_only_directory_and_its_missing_parents(directory_it_names)
        .map_err(|source| refusal(format!("the directory could not be created ({source})")))?;
    match std::os::unix::fs::symlink(directory_it_names, link) {
        Ok(()) => return Ok(()),
        Err(failure) if failure.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(failure) => return Err(refusal(format!("the link could not be made ({failure})"))),
    }
    let metadata = std::fs::symlink_metadata(link).map_err(|source| {
        refusal(format!(
            "what stands there could not be inspected ({source})"
        ))
    })?;
    if !metadata.file_type().is_symlink() {
        return Err(refusal(
            "something other than a symlink stands there".to_string(),
        ));
    }
    if metadata.uid() != uid {
        return Err(refusal(format!(
            "a link owned by uid {}, not uid {uid}, stands there",
            metadata.uid()
        )));
    }
    let named = std::fs::read_link(link)
        .map_err(|source| refusal(format!("the link there could not be read ({source})")))?;
    if named != directory_it_names {
        return Err(refusal(format!(
            "a link naming {} stands there",
            named.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
