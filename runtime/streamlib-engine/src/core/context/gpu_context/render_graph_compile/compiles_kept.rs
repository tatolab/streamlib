// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The compiles a retained program keeps, for the ticks whose graphs compile
//! alike.

use std::sync::Arc;

use parking_lot::Mutex;

use super::{
    CompiledRenderGraph, RenderGraphOfOneCompile, RenderGraphRefused, compile_the_render_graph,
};

/// How many compiles one program keeps, at most: one for each way its passes
/// run and each state its surfaces enter in, which settle into a few as each
/// texture it rotates through comes round again.
pub(super) const MOST_COMPILES_KEPT: usize = 16;

/// The latest compiles of one program's ticks, shared by every clone.
#[derive(Clone, Debug, Default)]
pub(crate) struct RenderGraphCompilesKept {
    /// The one used longest ago first.
    kept: Arc<Mutex<Vec<KeptCompile>>>,
}

#[derive(Debug)]
struct KeptCompile {
    compiled_from: RenderGraphOfOneCompile,
    compiled: Arc<CompiledRenderGraph>,
}

/// A compile of a graph, and whether it was kept from an earlier one.
pub(crate) struct CompileFound {
    pub(crate) compiled: Arc<CompiledRenderGraph>,
    pub(crate) was_kept: bool,
}

impl RenderGraphCompilesKept {
    /// The compile of `graph`: one kept from a graph that compiles alike, or
    /// a new one, kept in place of the one used longest ago.
    pub(crate) fn compile_of(
        &self,
        graph: &RenderGraphOfOneCompile,
    ) -> Result<CompileFound, RenderGraphRefused> {
        let mut kept = self.kept.lock();
        if let Some(place) = kept
            .iter()
            .rposition(|earlier| earlier.compiled_from.compiles_as(graph))
        {
            kept[place..].rotate_left(1);
            let compiled = Arc::clone(&kept[kept.len() - 1].compiled);
            return Ok(CompileFound {
                compiled,
                was_kept: true,
            });
        }
        let compiled = Arc::new(compile_the_render_graph(graph)?);
        if kept.len() == MOST_COMPILES_KEPT {
            kept.remove(0);
        }
        kept.push(KeptCompile {
            compiled_from: graph.clone(),
            compiled: Arc::clone(&compiled),
        });
        Ok(CompileFound {
            compiled,
            was_kept: false,
        })
    }
}
