// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The code and the place of a refusal that comes from a typed source: one exhaustive match over
//! the project repository's refusals and one over the engine's errors, so a new case does not
//! compile until it has a code.

use streamlib::sdk::descriptors::{PinConversion, PinLinkRefusal};
use streamlib::sdk::error::{Error, PortDirection, WhyANodeOfAProjectIsNotRunning};
use streamlib_project_repository::ProjectRepositoryRefusal;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ControlOperationRefusalCode, ControlOperationRefusalOnTheWire, NodeNotRunningBecauseOnTheWire,
    ProjectFilePlaceOnTheWire,
};

/// What a refusal tells a caller beside its words: its code, and the node, input, file or
/// reason it names.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct RefusalCodeAndPlace {
    pub(crate) refusal_code: ControlOperationRefusalCode,
    pub(crate) refused_node: Option<String>,
    pub(crate) refused_input: Option<String>,
    pub(crate) refused_file: Option<ProjectFilePlaceOnTheWire>,
    pub(crate) not_running_because: Option<NodeNotRunningBecauseOnTheWire>,
    /// The one conversion a module or the project's own node declares that bridges a refused
    /// link, which a caller places with one more call.
    pub(crate) conversion_to_place: Option<Box<PinConversion>>,
}

impl RefusalCodeAndPlace {
    /// A refusal coded `refusal_code` that names no place.
    pub(crate) fn coded(refusal_code: ControlOperationRefusalCode) -> Self {
        Self {
            refusal_code,
            ..Self::default()
        }
    }

    /// A refusal coded `refusal_code` about the project file at `path`.
    fn of_the_file(refusal_code: ControlOperationRefusalCode, path: &str) -> Self {
        Self {
            refusal_code,
            refused_file: Some(ProjectFilePlaceOnTheWire {
                path: path.to_owned(),
                line: None,
                column: None,
            }),
            ..Self::default()
        }
    }

    /// The refusal of `action` this code and place make, in `runtime_words`.
    pub(crate) fn on_the_refusal_of(
        self,
        action: &str,
        runtime_words: impl Into<String>,
    ) -> ControlOperationRefusalOnTheWire {
        ControlOperationRefusalOnTheWire {
            refused_node: self.refused_node,
            refused_input: self.refused_input,
            refused_file: self.refused_file,
            not_running_because: self.not_running_because,
            ..ControlOperationRefusalOnTheWire::of_the_action(
                action,
                self.refusal_code,
                runtime_words,
            )
        }
    }

    /// The code and place of a project repository's refusal.
    pub(crate) fn of_a_project_repository_refusal(refusal: &ProjectRepositoryRefusal) -> Self {
        use ControlOperationRefusalCode::{
            CompNotFound, FileChangedSinceItWasRead, FileNotFound, Refused, RuntimeFailed,
        };
        match refusal {
            ProjectRepositoryRefusal::NoSuchProjectFile(path)
            | ProjectRepositoryRefusal::NoSuchProjectFolder(path) => {
                Self::of_the_file(FileNotFound, path)
            }
            ProjectRepositoryRefusal::ProjectFileChangedSinceItWasRead { path, .. }
            | ProjectRepositoryRefusal::ProjectFileRemovedSinceItWasRead(path) => {
                Self::of_the_file(FileChangedSinceItWasRead, path)
            }
            ProjectRepositoryRefusal::ProjectFilePathRefused { path, .. }
            | ProjectRepositoryRefusal::ProjectFileAlreadyExists(path)
            | ProjectRepositoryRefusal::NodeUiElementNotRegistered { path, .. }
            | ProjectRepositoryRefusal::ProjectFileWrittenByAnotherAction { path, .. }
            | ProjectRepositoryRefusal::ProjectFileChangedSinceItWasRecorded { path }
            | ProjectRepositoryRefusal::ProjectFileAlreadyHoldsThisContent(path)
            | ProjectRepositoryRefusal::AssetPathRefused { path, .. }
            | ProjectRepositoryRefusal::AssetPathHeldByAnotherAsset { path, .. }
            | ProjectRepositoryRefusal::AssetPathHoldsAnotherFile { path }
            | ProjectRepositoryRefusal::GraphOperationRefused { path, .. }
            | ProjectRepositoryRefusal::GraphDocumentUnreadable { path, .. }
            | ProjectRepositoryRefusal::CompDocumentEditedSinceItWasWritten { path } => {
                Self::of_the_file(Refused, path)
            }
            ProjectRepositoryRefusal::NoSuchProject(_) => Self::coded(CompNotFound),
            ProjectRepositoryRefusal::HoldsRetiredStreams { .. } => {
                Self::of_the_file(Refused, "projects")
            }
            ProjectRepositoryRefusal::ConfigReferencesNoAsset { node, .. } => Self {
                refused_node: Some(node.to_string()),
                ..Self::coded(Refused)
            },
            ProjectRepositoryRefusal::ChangeSetNoSuchValue { node, input, .. } => Self {
                refused_node: Some(node.to_string()),
                refused_input: Some(input.clone()),
                ..Self::coded(Refused)
            },
            ProjectRepositoryRefusal::ProjectFileUnreadable { path, .. }
            | ProjectRepositoryRefusal::AssetSidecarUnreadable { path, .. }
            | ProjectRepositoryRefusal::PyprojectUnreadable { path, .. } => {
                Self::of_the_file(Refused, &path.to_string_lossy())
            }
            ProjectRepositoryRefusal::Io(_)
            | ProjectRepositoryRefusal::History(_)
            | ProjectRepositoryRefusal::Json(_) => Self::coded(RuntimeFailed),
            ProjectRepositoryRefusal::NotAProject { .. }
            | ProjectRepositoryRefusal::AlreadyAProject { .. }
            | ProjectRepositoryRefusal::ProjectDirectoryAlreadyExists { .. }
            | ProjectRepositoryRefusal::ProjectArchiveIsAFolder { .. }
            | ProjectRepositoryRefusal::ProjectAlreadyCommitted { .. }
            | ProjectRepositoryRefusal::ProjectDirectoryNotAbsolute(_)
            | ProjectRepositoryRefusal::ProjectDirectoryTooLongForWindows { .. }
            | ProjectRepositoryRefusal::AssetNamedTwice { .. }
            | ProjectRepositoryRefusal::NoSuchAsset(_)
            | ProjectRepositoryRefusal::CompAssetsAreNotImported
            | ProjectRepositoryRefusal::UploadImportedWithNoPathNamesNoFileName
            | ProjectRepositoryRefusal::ImportFileNameRefused { .. }
            | ProjectRepositoryRefusal::ExpectedSha256IsNotADigest(_)
            | ProjectRepositoryRefusal::CompAssetsAreNotReplaced(_)
            | ProjectRepositoryRefusal::CompAssetHasNoImportSettings(_)
            | ProjectRepositoryRefusal::AssetStillReferenced { .. }
            | ProjectRepositoryRefusal::BlankProjectName
            | ProjectRepositoryRefusal::BlankNodeTypeMovedIntoAGroup
            | ProjectRepositoryRefusal::NodeTypeGroupIsNotAPath { .. }
            | ProjectRepositoryRefusal::OcioIsNotAnOcioName { .. }
            | ProjectRepositoryRefusal::ExternalControlBindingDoesNotRead { .. }
            | ProjectRepositoryRefusal::NoSuchExternalControlBinding(_)
            | ProjectRepositoryRefusal::NoOcioFileInTheProject { .. }
            | ProjectRepositoryRefusal::CoverIsNotAMediaAsset { .. }
            | ProjectRepositoryRefusal::AssetIsTheProjectCover(_)
            | ProjectRepositoryRefusal::DuplicateIntoAnExistingPath { .. }
            | ProjectRepositoryRefusal::DuplicateIntoTheProjectItself { .. }
            | ProjectRepositoryRefusal::DisplayNameShowsNothing(_)
            | ProjectRepositoryRefusal::NothingToUndo { .. }
            | ProjectRepositoryRefusal::NothingToRedo { .. }
            | ProjectRepositoryRefusal::ImportsDeclareOneDistribution { .. }
            | ProjectRepositoryRefusal::ImportRequirementsUnresolvable { .. }
            | ProjectRepositoryRefusal::ImportSourceUnreadable { .. }
            | ProjectRepositoryRefusal::ModuleArchiveNotFetched { .. }
            | ProjectRepositoryRefusal::NoSuchUpload(_)
            | ProjectRepositoryRefusal::UploadHoldsOtherBytes { .. }
            | ProjectRepositoryRefusal::EmptyTransaction
            | ProjectRepositoryRefusal::AuthorWithoutAName
            | ProjectRepositoryRefusal::RequestWithoutAnIdOrWords
            | ProjectRepositoryRefusal::NoSuchPendingChange(_)
            | ProjectRepositoryRefusal::EachValueAlreadyPutBack(_)
            | ProjectRepositoryRefusal::TrackedFileAndFolderShareAName { .. }
            | ProjectRepositoryRefusal::ProjectImportsItself(_)
            | ProjectRepositoryRefusal::ImportAlreadyHeld(_)
            | ProjectRepositoryRefusal::NoSuchImport(_)
            | ProjectRepositoryRefusal::ImportFolderAlreadyHeld { .. }
            | ProjectRepositoryRefusal::CoreProjectImportFolderTaken { .. }
            | ProjectRepositoryRefusal::ImportFolderRefused { .. }
            | ProjectRepositoryRefusal::ImportSourceNotAnAbsolutePath { .. }
            | ProjectRepositoryRefusal::ImportSourceHoldsNoProject { .. }
            | ProjectRepositoryRefusal::ImportSourceHoldsAnotherProject { .. }
            | ProjectRepositoryRefusal::ImportHoldsNoAsset { .. }
            | ProjectRepositoryRefusal::AssetFileMissing { .. }
            | ProjectRepositoryRefusal::ImportEditedSinceItsCopy { .. }
            | ProjectRepositoryRefusal::ImportStillReferenced { .. }
            | ProjectRepositoryRefusal::BlankIdempotencyKey
            | ProjectRepositoryRefusal::ImportSourceNeitherAPathNorAnUpload(_)
            | ProjectRepositoryRefusal::TransactionFormatNewerThanThisRuntime { .. }
            | ProjectRepositoryRefusal::NoSuchSampleProject { .. }
            | ProjectRepositoryRefusal::SampleProjectMainCompHoldsNoAsset { .. }
            | ProjectRepositoryRefusal::SampleProjectCopyWouldOverwrite { .. } => {
                Self::coded(Refused)
            }
        }
    }

    /// The code and place of an engine's error. A variant that holds only words answers
    /// `refused`, `Runtime` and `ShaderCompilation` among them, since the engine words
    /// refusals a caller can act on with them. The words-only variants that answer
    /// `runtime_failed` are `GpuError`, `TextureError`, `BufferError`, `ClockError`, `Io`,
    /// `EngineResourceRefusedAtAProjectsStart`, `ReservedPublisherSubscriberSlotOccupied`,
    /// `BagDecodeFailed` and `BagEncodeFailed`, each a failure of the runtime's own resources.
    /// A variant with fields is coded by what it names.
    pub(crate) fn of_an_engine_error(refusal: &Error) -> Self {
        use ControlOperationRefusalCode::{
            InputTakesNoWire, InputValueNotValid, LinkAlreadyExists, LinkNeedsAModuleConversion,
            LinkPinTypesDoNotConnect, LinkStreamsIntoAValueOnlyInput, NodeNameTaken, NodeNotFound,
            NodeNotRunning, NodeTypeNotFound, PortNotFound, Refused, RuntimeFailed,
            ShaderNodeFusedGroupNotBuilt,
        };
        match refusal {
            Error::NodeOfAProjectIsNotRunning {
                not_running_because,
                ..
            } => Self {
                not_running_because: Some(match not_running_because {
                    WhyANodeOfAProjectIsNotRunning::HeldFromItsDocument => {
                        NodeNotRunningBecauseOnTheWire::HeldFromItsDocument
                    }
                    WhyANodeOfAProjectIsNotRunning::Preparing => {
                        NodeNotRunningBecauseOnTheWire::Preparing
                    }
                    WhyANodeOfAProjectIsNotRunning::NodeFailed => {
                        NodeNotRunningBecauseOnTheWire::NodeFailed
                    }
                }),
                ..Self::coded(NodeNotRunning)
            },
            Error::NodePortNotFound {
                port_name,
                direction,
                ..
            }
            | Error::NodeTypePortNotFound {
                port_name,
                direction,
                ..
            } => Self {
                refused_input: (*direction == PortDirection::Input).then(|| port_name.clone()),
                ..Self::coded(PortNotFound)
            },
            Error::CompHasNoInputNamed { input, .. } => Self {
                refused_input: Some(input.clone()),
                ..Self::coded(PortNotFound)
            },
            Error::NodeInACompHasNoOutputPortNamed { node, .. } => Self {
                refused_node: Some(node.clone()),
                ..Self::coded(PortNotFound)
            },
            Error::PortHasNoMemberNamed(_) => Self::coded(PortNotFound),
            Error::NodeNotFound(_) => Self::coded(NodeNotFound),
            Error::UnknownNodeType { .. } | Error::BuiltInNodeTypeMovedToAModule { .. } => {
                Self::coded(NodeTypeNotFound)
            }
            Error::NodeNameTaken { .. } => Self::coded(NodeNameTaken),
            Error::InputValueNotTaken { input, .. } => Self {
                refused_input: Some(input.clone()),
                ..Self::coded(InputValueNotValid)
            },
            Error::LinkAlreadyExists(_) => Self::coded(LinkAlreadyExists),
            Error::ShaderNodeFusedGroupNotBuilt { evaluated_by, .. } => Self {
                refused_node: Some(evaluated_by.clone()),
                ..Self::coded(ShaderNodeFusedGroupNotBuilt)
            },
            Error::PinLinkRefused(refusal) => match refusal.as_ref() {
                PinLinkRefusal::InputTakesNoWire {
                    node_name,
                    input_name,
                } => Self {
                    refused_node: Some(node_name.clone()),
                    refused_input: Some(input_name.clone()),
                    ..Self::coded(InputTakesNoWire)
                },
                PinLinkRefusal::ProjectIntoAValueOnlyInput {
                    node_name,
                    input_name,
                    ..
                } => Self {
                    refused_node: Some(node_name.clone()),
                    refused_input: Some(input_name.clone()),
                    ..Self::coded(LinkStreamsIntoAValueOnlyInput)
                },
                PinLinkRefusal::PinTypesDoNotConnect {
                    conversions_that_bridge,
                    ..
                }
                | PinLinkRefusal::MeaningsNeedAConversion {
                    conversions_that_bridge,
                    ..
                } if !conversions_that_bridge.is_empty()
                    && !conversions_that_bridge
                        .iter()
                        .any(PinConversion::may_be_inserted) =>
                {
                    Self {
                        conversion_to_place: match conversions_that_bridge.as_slice() {
                            [conversion] => Some(Box::new(conversion.clone())),
                            _ => None,
                        },
                        ..Self::coded(LinkNeedsAModuleConversion)
                    }
                }
                PinLinkRefusal::PinTypesDoNotConnect { .. }
                | PinLinkRefusal::MeaningsNeedAConversion { .. }
                | PinLinkRefusal::BundleFrameIntoAnUntypedInput { .. } => {
                    Self::coded(LinkPinTypesDoNotConnect)
                }
            },
            Error::GpuError(_)
            | Error::EngineResourceRefusedAtAProjectsStart(_)
            | Error::TextureError(_)
            | Error::BufferError(_)
            | Error::SurfaceFrameRecycled { .. }
            | Error::EverySlotInTheNodeOutputPoolIsInUse { .. }
            | Error::SharedBufferNotYetReleasedByItsConsumer { .. }
            | Error::GpuPoolClaimantColumnsExhausted { .. }
            | Error::EveryOneOffAcquisitionOfThisShapeTheNodeMayHoldIsHeld { .. }
            | Error::FrameAllocationRefusedPastTheDeviceMemoryHeapBudget { .. }
            | Error::FrameAllocationRefusedNearTheDeviceMemoryAllocationCountLimit { .. }
            | Error::FrameAllocationRefusedPastTheMetalWorkingSetBudget { .. }
            | Error::ClockError(_)
            | Error::Io(_)
            | Error::ComputedValueBuildThreadNotStarted { .. }
            | Error::ReservedPublisherSubscriberSlotOccupied(_)
            | Error::BagDecodeFailed(_)
            | Error::BagEncodeFailed(_)
            | Error::ChannelSampleStampsAPayloadPastTheSample { .. } => Self::coded(RuntimeFailed),
            Error::Runtime(_)
            | Error::ShaderCompilation(_)
            | Error::GraphError(_)
            | Error::PortError(_)
            | Error::Link(_)
            | Error::LinkNotFound(_)
            | Error::LinkNotWired(_)
            | Error::LinkAlreadyDisconnected(_)
            | Error::InvalidLink(_)
            | Error::ChannelNameChunkIsNotOneAddressChunk { .. }
            | Error::ChannelNameTooLong { .. }
            | Error::ExposedNameCastsToNothing(_)
            | Error::OutputPortNotExposedToTheReader(_)
            | Error::InvalidGraph(_)
            | Error::NodeTypesNotDescribed { .. }
            | Error::NodeConfigRefused { .. }
            | Error::DescriptorPortNameNotCast { .. }
            | Error::DescriptorPortNameDeclaredTwice { .. }
            | Error::StreamFactsOfAnotherPinType(_)
            | Error::Configuration(_)
            | Error::CaptureDeviceAccessNeverAskedFor { .. }
            | Error::DeviceRefused(_)
            | Error::CallRefusedInAFrame(_)
            | Error::Config(_)
            | Error::NotSupported(_)
            | Error::NotFound(_)
            | Error::BagKeyMissing { .. }
            | Error::BagTypeMismatch { .. }
            | Error::PayloadExceedsChannelCeiling { .. }
            | Error::AudioWindowStageCannotReadTheBag { .. }
            | Error::AudioWindowStageChannelConversionRefused { .. }
            | Error::Other(_) => Self::coded(Refused),
        }
    }
}

#[cfg(test)]
mod tests;
