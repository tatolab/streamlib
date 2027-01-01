// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one declaration every recorded pass is lowered from: what each pass
//! runs, the resources it reads, the targets it writes and how they load and
//! store, each resource named by its index into the list's table.
//!
//! Pure data: nothing here names a device, an image, a layout, a descriptor
//! slot or a ring slot, so a list is checked and its dependencies derived with
//! no GPU. A mistake is refused as the pass is pushed, by name, never once a
//! recording is open. The order passes are pushed in is the order they run and
//! the only versioning a resource has.

mod declare_time_checks;
mod dependency_edges;
mod kernel_interface;
mod pass;
mod pass_declaration_refused;

#[cfg(test)]
pub(super) mod tests;

#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "the dependency edges' types, which only the module's tests name"
    )
)]
pub(crate) use dependency_edges::{
    DependencyHazard, DependencyOver, PassDependency, SubresourceTouched, dependency_edges_over,
};
#[cfg(test)]
pub(crate) use kernel_interface::KernelBindingInterface;
pub(crate) use kernel_interface::{
    KernelBindingKind, KernelInterface, storage_access_of_a_graphics_binding,
};
pub(crate) use pass::{
    AccessUsage, ClearValue, ComputePass, DeclaredKernel, LoadOp, MeshesToBuildAgain,
    NamedResource, PassDeclaration, PassKind, PassStages, RasterDraw, RasterPass, ResourceAccess,
    StorageAccess, StoreOp, SubresourceRange, UniformBufferFill,
};
pub(crate) use pass_declaration_refused::{PassDeclarationRefused, PassNamed};

use crate::core::rhi::{TextureFormat, TextureUsages};

/// A resource's place in its list's [`ResourceTable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ResourceIndex(u32);

impl ResourceIndex {
    #[cfg(test)]
    pub(crate) const fn new(index: u32) -> Self {
        Self(index)
    }

    pub(crate) const fn value(self) -> u32 {
        self.0
    }
}

impl std::fmt::Display for ResourceIndex {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "resource {}", self.0)
    }
}

/// A pass's place in its [`PassList`], which is the order it runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct PassIndex(u32);

impl PassIndex {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "called only by the dependency edges, which only the module's tests call"
        )
    )]
    pub(crate) const fn new(index: u32) -> Self {
        Self(index)
    }

    pub(crate) const fn value(self) -> u32 {
        self.0
    }
}

/// The shape of a texture the engine holds for a list: the list names it by
/// this alone and never holds a handle to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeclaredTextureDescriptor {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: TextureFormat,
    pub(crate) usage: TextureUsages,
    pub(crate) mip_level_count: u32,
    pub(crate) array_layer_count: u32,
}

/// What kind of resource a declared one is: an imported one's as it was
/// declared, every other one a texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeclaredResourceKind {
    Texture,
    StorageBuffer,
    /// A buffer of vertices or indices a draw pulls from, or of corners a
    /// scene is built over.
    GeometryBuffer,
    PixelBuffer,
    /// A top-level acceleration structure rays are traced through.
    AccelerationStructure,
}

/// A texture the list writes for its node's output, bound to the node output
/// pool `output_pool_key`: the engine picks the slot of that pool each frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExportedTexture {
    pub(crate) output_pool_key: String,
    /// How many slots the pool rotates through before the slots its output
    /// links keep.
    pub(crate) rotation_depth: u32,
    pub(crate) descriptor: DeclaredTextureDescriptor,
}

/// One resource of a list, by the class that says who holds it and for how
/// long.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DeclaredResource {
    /// Held by the engine for the list, named by its descriptor alone; the
    /// node never holds a handle to it.
    Transient(DeclaredTextureDescriptor),
    /// Two textures of one descriptor the engine flips each frame: a pass
    /// writes the current one and reads the previous frame's. Never aliased.
    TemporalHistory(DeclaredTextureDescriptor),
    /// A resource whose identity arrives with each frame, of the kind it was
    /// declared as.
    Imported(DeclaredResourceKind),
    /// A texture handed on through a node output pool.
    Exported(ExportedTexture),
}

impl DeclaredResource {
    /// The descriptor the engine holds this resource by; `None` for an
    /// imported one, whose shape arrives with it.
    pub(crate) fn descriptor(&self) -> Option<&DeclaredTextureDescriptor> {
        match self {
            Self::Transient(descriptor) | Self::TemporalHistory(descriptor) => Some(descriptor),
            Self::Exported(exported) => Some(&exported.descriptor),
            Self::Imported(_) => None,
        }
    }

    /// The kind of resource this is, an imported one's as declared and every
    /// other one a texture.
    pub(crate) fn kind(&self) -> DeclaredResourceKind {
        match self {
            Self::Imported(kind) => *kind,
            Self::Transient(_) | Self::TemporalHistory(_) | Self::Exported(_) => {
                DeclaredResourceKind::Texture
            }
        }
    }

    /// The name of this resource's class, for a refusal to say.
    pub(crate) fn class_name(&self) -> &'static str {
        match self {
            Self::Transient(_) => "transient",
            Self::TemporalHistory(_) => "temporal history",
            Self::Imported(_) => "imported",
            Self::Exported(_) => "exported",
        }
    }
}

/// Which of a temporal history resource's two textures an access names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum HistoryView {
    /// The texture this frame writes.
    Current,
    /// The texture the frame before wrote, which this frame only reads.
    Previous,
}

impl HistoryView {
    /// What a refusal calls this view.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Previous => "previous",
        }
    }
}

/// Every resource a list names, each with the name a refusal calls it by.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ResourceTable {
    resources: Vec<(String, DeclaredResource)>,
}

impl ResourceTable {
    /// Add `resource` under `name`, answering the index passes name it by.
    pub(crate) fn declare(
        &mut self,
        name: impl Into<String>,
        resource: DeclaredResource,
    ) -> ResourceIndex {
        let index = u32::try_from(self.resources.len())
            .expect("a table holds fewer resources than a u32 counts");
        self.resources.push((name.into(), resource));
        ResourceIndex(index)
    }

    pub(crate) fn get(&self, index: ResourceIndex) -> Option<&DeclaredResource> {
        self.resources
            .get(index.0 as usize)
            .map(|(_, resource)| resource)
    }

    /// The name `index` was declared under; `None` outside the table.
    pub(crate) fn name_of(&self, index: ResourceIndex) -> Option<&str> {
        self.resources
            .get(index.0 as usize)
            .map(|(name, _)| name.as_str())
    }

    pub(crate) fn len(&self) -> usize {
        self.resources.len()
    }
}

/// Passes in the order they run, over one table of resources.
#[derive(Debug, Clone, Default)]
pub(crate) struct PassList {
    resources: ResourceTable,
    passes: Vec<PassDeclaration>,
}

impl PassList {
    /// Add `resource` under `name` to the list's table, answering the index
    /// passes name it by.
    pub(crate) fn declare_resource(
        &mut self,
        name: impl Into<String>,
        resource: DeclaredResource,
    ) -> ResourceIndex {
        self.resources.declare(name, resource)
    }

    /// Add `pass` to run after every pass pushed before it, answering its
    /// index; refused by name, leaving the list as it was, when it reads and
    /// writes one subresource, names one slot twice, names a stage its pass
    /// kind, its usage or its kernel's binding does not run in, names a
    /// resource outside the table or names it as the wrong class or kind,
    /// targets more than one subresource, loads or stores what it only reads,
    /// or is a copy or mip-chain fill its source and destination cannot run.
    pub(crate) fn push(
        &mut self,
        pass: PassDeclaration,
    ) -> Result<PassIndex, PassDeclarationRefused> {
        let index = PassIndex(
            u32::try_from(self.passes.len()).expect("a list holds fewer passes than a u32 counts"),
        );
        declare_time_checks::refuse_what_the_pass_cannot_declare(
            &self.resources,
            PassNamed::new(index, &pass.name),
            &pass,
        )?;
        self.passes.push(pass);
        Ok(index)
    }

    pub(crate) fn resources(&self) -> &ResourceTable {
        &self.resources
    }

    pub(crate) fn passes(&self) -> &[PassDeclaration] {
        &self.passes
    }

    /// Every dependency between the list's passes, derived from what each
    /// reads and writes alone, in declared order: by the later pass, then its
    /// accesses in order. See [`PassDependency`].
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "called only by the module's tests")
    )]
    pub(crate) fn dependency_edges(&self) -> Vec<PassDependency> {
        dependency_edges::dependency_edges_of(&self.resources, &self.passes)
    }
}
