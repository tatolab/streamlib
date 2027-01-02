// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A link onto a port of a node placing a comp, as the project's files and history hold it:
//! by the UUID of the placed comp's interface node declaring the port. Each graph document,
//! and each operation of a recorded transaction, is read naming the port as the placed comp
//! declares it now, and written naming it by that UUID.

use super::*;
use crate::comp_fragment_references::the_comp_document_of_an_import_as_its_file_holds_it;
use crate::comp_graph_document::CompGraphOperation;
use crate::comp_graph_placed_comp_ports::{
    PortsAPlacedCompDeclares, each_link_onto_a_placed_comp_named_by_its_interface_node,
    each_link_onto_a_placed_comp_named_by_its_port, each_placing_node_in,
};
use streamlib_runtime_client_contract::once_no_program_holds_it::read_a_file_once_no_program_holds_it;

impl ProjectRepository {
    /// The ports the comp `held_project`, the input value `comp` of a node placing one, places
    /// declare: a comp of the project as `staged_documents` holds it, or as it is on disk, or
    /// a project of an import as the import's folder holds it; `None` when it does not read.
    fn the_ports_a_placed_comp_declares(
        &self,
        assets: &BTreeMap<Uuid, ProjectAsset>,
        staged_documents: Option<&BTreeMap<Uuid, CompGraphDocument>>,
        held_project: &Value,
    ) -> Option<PortsAPlacedCompDeclares> {
        let the_comp = Uuid::parse_str(held_project.get("asset")?.as_str()?).ok()?;
        if let Some(from) = held_project.get("from") {
            let from = Uuid::parse_str(from.as_str()?).ok()?;
            let (document, _) = the_comp_document_of_an_import_as_its_file_holds_it(
                &self.project_directory,
                from,
                the_comp,
            )
            .ok()?;
            let nodes = document.get("nodes")?.as_array()?;
            return Some(PortsAPlacedCompDeclares::of(
                nodes.iter().filter_map(Value::as_object),
            ));
        }
        if let Some(staged) = staged_documents.and_then(|staged| staged.get(&the_comp)) {
            return Some(PortsAPlacedCompDeclares::of(staged.node_objects()));
        }
        Some(PortsAPlacedCompDeclares::of(
            self.the_document_on_disk(assets, the_comp)?.node_objects(),
        ))
    }

    /// The graph document of the comp asset `project` among `assets` as its file holds it now.
    fn the_document_on_disk(
        &self,
        assets: &BTreeMap<Uuid, ProjectAsset>,
        the_comp: Uuid,
    ) -> Option<CompGraphDocument> {
        let comp_asset = assets
            .get(&the_comp)
            .filter(|asset| asset.kind == ProjectAssetKind::Comp)?;
        let bytes = read_a_file_once_no_program_holds_it(
            comp_asset.path.on_disk_under(&self.project_directory),
        )
        .ok()?;
        CompGraphDocument::from_bytes(&bytes).ok()
    }

    /// `document`, read from its file, with each link onto a placed comp naming its port as
    /// the placed comp, among `assets` or an import, declares it now.
    pub(super) fn each_placed_comp_port_named_by_its_name(
        &self,
        assets: &BTreeMap<Uuid, ProjectAsset>,
        document: &mut CompGraphDocument,
    ) {
        document.edit_as_one_value(|value| {
            each_link_onto_a_placed_comp_named_by_its_port(value, &[], &mut |held_project| {
                self.the_ports_a_placed_comp_declares(assets, None, held_project)
            })
        });
    }

    /// The ports `held_project` places declare as of `named_as_of` of a transaction staging
    /// `staged_documents`, followed by those it declares as of the transaction's other end, so a
    /// name a link holds from that other end keeps the interface node it named.
    fn the_ports_a_placed_comp_declares_once_staged(
        &self,
        assets_before: &BTreeMap<Uuid, ProjectAsset>,
        staged_assets: &BTreeMap<Uuid, ProjectAsset>,
        staged_documents: &BTreeMap<Uuid, CompGraphDocument>,
        held_project: &Value,
        named_as_of: PortsNamedAsOf,
    ) -> Option<PortsAPlacedCompDeclares> {
        let staged = self.the_ports_a_placed_comp_declares(
            staged_assets,
            Some(staged_documents),
            held_project,
        );
        let before = self.the_ports_a_placed_comp_declares(assets_before, None, held_project);
        let (first, then) = match named_as_of {
            PortsNamedAsOf::TheTransactionsEnd => (staged, before),
            PortsNamedAsOf::TheTransactionsStart => (before, staged),
        };
        match (first, then) {
            (Some(first), Some(then)) => Some(first.followed_by(then)),
            (first, then) => first.or(then),
        }
    }

    /// Each of `staged_documents` as its file is to hold it, each link onto a placed comp
    /// naming its port by the UUID of the interface node declaring it. Read before any file of
    /// the transaction is written.
    pub(super) fn the_staged_documents_as_written(
        &self,
        staged_assets: &BTreeMap<Uuid, ProjectAsset>,
        staged_documents: &BTreeMap<Uuid, CompGraphDocument>,
    ) -> Result<BTreeMap<Uuid, CompGraphDocument>, ProjectRepositoryRefusal> {
        let assets_before = self.every_asset()?;
        Ok(staged_documents
            .iter()
            .map(|(the_comp, staged_document)| {
                let mut as_written = staged_document.clone();
                as_written.edit_as_one_value(|value| {
                    each_link_onto_a_placed_comp_named_by_its_interface_node(
                        value,
                        &[],
                        &mut |held_project| {
                            self.the_ports_a_placed_comp_declares_once_staged(
                                &assets_before,
                                staged_assets,
                                staged_documents,
                                held_project,
                                PortsNamedAsOf::TheTransactionsEnd,
                            )
                        },
                    )
                });
                (*the_comp, as_written)
            })
            .collect())
    }

    /// `transaction` as history records it: each link onto a placed comp an operation names,
    /// in a graph edit or a whole graph document, naming its port by the UUID of the interface
    /// node declaring it once `staged_documents` apply. Read before any file of the transaction
    /// is written.
    pub(super) fn the_transaction_as_recorded(
        &self,
        transaction: &ProjectTransaction,
        staged_assets: &BTreeMap<Uuid, ProjectAsset>,
        staged_documents: &BTreeMap<Uuid, CompGraphDocument>,
    ) -> Result<ProjectTransaction, ProjectRepositoryRefusal> {
        let assets_before = self.every_asset()?;
        let placing_nodes_of = |the_comp: Uuid| {
            let mut placing_nodes = Vec::new();
            if let Some(document) = staged_documents
                .get(&the_comp)
                .cloned()
                .or_else(|| self.the_document_on_disk(&assets_before, the_comp))
            {
                each_placing_node_in(&document.to_value(), &mut placing_nodes);
            }
            placing_nodes
        };
        each_operation_of_the_transaction_renamed(
            transaction,
            &mut |value, the_comp, named_as_of| {
                each_link_onto_a_placed_comp_named_by_its_interface_node(
                    value,
                    &placing_nodes_of(the_comp),
                    &mut |held_project| {
                        self.the_ports_a_placed_comp_declares_once_staged(
                            &assets_before,
                            staged_assets,
                            staged_documents,
                            held_project,
                            named_as_of,
                        )
                    },
                )
            },
        )
    }

    /// The ports placed comps declare now, each file read once however many transactions are
    /// read with them.
    pub(super) fn the_ports_placed_comps_declare_now(
        &self,
    ) -> Result<PortsPlacedCompsDeclareNow<'_>, ProjectRepositoryRefusal> {
        Ok(PortsPlacedCompsDeclareNow {
            repository: self,
            assets: self.every_asset()?,
            placing_nodes_of_each_comp: RefCell::default(),
            ports_of_each_placed_comp: RefCell::default(),
        })
    }
}

/// The ports placed comps declare now, each file holding one read the first time it is asked
/// for.
pub(super) struct PortsPlacedCompsDeclareNow<'repository> {
    repository: &'repository ProjectRepository,
    assets: BTreeMap<Uuid, ProjectAsset>,
    placing_nodes_of_each_comp: RefCell<HashMap<Uuid, Vec<(Uuid, Value)>>>,
    ports_of_each_placed_comp: RefCell<Vec<(Value, Option<PortsAPlacedCompDeclares>)>>,
}

impl PortsPlacedCompsDeclareNow<'_> {
    /// `applied`, as history records it, with each link onto a placed comp an operation names
    /// naming its port as the placed comp declares it now.
    pub(super) fn the_transaction_as_read_now(
        &self,
        mut applied: AppliedProjectTransaction,
    ) -> Result<AppliedProjectTransaction, ProjectRepositoryRefusal> {
        let transaction = &mut applied.transaction;
        for operation in transaction
            .operations
            .iter_mut()
            .chain(&mut transaction.inverse_operations)
        {
            self.name_each_port_as_declared_now(operation)?;
        }
        Ok(applied)
    }

    /// Name in `operation`, as history records it, each port of a link onto a placed comp as
    /// the placed comp declares it now.
    pub(super) fn name_each_port_as_declared_now(
        &self,
        operation: &mut ProjectOperation,
    ) -> Result<(), ProjectRepositoryRefusal> {
        rename_the_operation(
            operation,
            PortsNamedAsOf::TheTransactionsEnd,
            &mut |value, the_comp, _| {
                let mut placing_nodes_of_each_comp = self.placing_nodes_of_each_comp.borrow_mut();
                let placing_nodes =
                    placing_nodes_of_each_comp
                        .entry(the_comp)
                        .or_insert_with(|| {
                            let mut placing_nodes = Vec::new();
                            if let Some(document) =
                                self.repository.the_document_on_disk(&self.assets, the_comp)
                            {
                                each_placing_node_in(&document.to_value(), &mut placing_nodes);
                            }
                            placing_nodes
                        });
                each_link_onto_a_placed_comp_named_by_its_port(
                    value,
                    placing_nodes,
                    &mut |held_project| self.the_ports_of(held_project),
                )
            },
        )
    }

    fn the_ports_of(&self, held_project: &Value) -> Option<PortsAPlacedCompDeclares> {
        let mut ports_of_each_placed_comp = self.ports_of_each_placed_comp.borrow_mut();
        if let Some((_, ports)) = ports_of_each_placed_comp
            .iter()
            .find(|(read, _)| read == held_project)
        {
            return ports.clone();
        }
        let ports =
            self.repository
                .the_ports_a_placed_comp_declares(&self.assets, None, held_project);
        ports_of_each_placed_comp.push((held_project.clone(), ports.clone()));
        ports
    }
}

/// Which end of a transaction an operation's links name each placed comp's ports as of.
#[derive(Clone, Copy)]
enum PortsNamedAsOf {
    TheTransactionsStart,
    TheTransactionsEnd,
}

/// `transaction` with `rename` made on each of its operations and inverse operations that
/// edits a comp's graph, or writes or takes out its document whole, as one JSON value, with
/// the project it is on and the end of the transaction its links name ports as of.
///
/// A carry of the links onto a placed comp's ports is renamed in the links it takes out
/// alone: the links it puts back name each port as the edit inside the placed comp beside it
/// in the transaction leaves it, which its undo or redo leaves it as again, while the links it
/// takes out name the port as it is when the carry applies, which another edit may change. A
/// carry's own links name ports as of the transaction's start, and its inverse's as of its end.
fn each_operation_of_the_transaction_renamed(
    transaction: &ProjectTransaction,
    rename: &mut dyn FnMut(&mut Value, Uuid, PortsNamedAsOf),
) -> Result<ProjectTransaction, ProjectRepositoryRefusal> {
    let mut renamed = transaction.clone();
    let each_operation = renamed
        .operations
        .iter_mut()
        .map(|operation| (operation, PortsNamedAsOf::TheTransactionsStart))
        .chain(
            renamed
                .inverse_operations
                .iter_mut()
                .map(|operation| (operation, PortsNamedAsOf::TheTransactionsEnd)),
        );
    for (operation, a_carry_names_ports_as_of) in each_operation {
        rename_the_operation(operation, a_carry_names_ports_as_of, rename)?;
    }
    Ok(renamed)
}

/// `rename` made on `operation`, as [`each_operation_of_the_transaction_renamed`] makes it.
fn rename_the_operation(
    operation: &mut ProjectOperation,
    a_carry_names_ports_as_of: PortsNamedAsOf,
    rename: &mut dyn FnMut(&mut Value, Uuid, PortsNamedAsOf),
) -> Result<(), ProjectRepositoryRefusal> {
    let the_comp = match operation {
        ProjectOperation::CompGraph(GraphOperationOnAComp {
            comp: the_comp,
            graph_operation:
                CompGraphOperation::CarryTheLinksOntoThePortsOfAPlacedComp {
                    port_links_taken_out,
                    ..
                },
        }) => {
            for taken_out in port_links_taken_out {
                rename(&mut taken_out.value, *the_comp, a_carry_names_ports_as_of);
            }
            return Ok(());
        }
        ProjectOperation::CompGraph(on_a_project) => on_a_project.comp,
        ProjectOperation::CompDocument(
            ProjectCompDocumentOperation::CreateCompDocument { comp: the_comp, .. }
            | ProjectCompDocumentOperation::DeleteCompDocument { comp: the_comp, .. },
        ) => *the_comp,
        _ => return Ok(()),
    };
    let mut value = serde_json::to_value(&*operation)?;
    rename(&mut value, the_comp, PortsNamedAsOf::TheTransactionsEnd);
    *operation = serde_json::from_value(value)?;
    Ok(())
}
