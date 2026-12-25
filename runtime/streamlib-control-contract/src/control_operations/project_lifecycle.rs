// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::{
    CreateProjectToolResult, DeleteProjectToolResult, DuplicateProjectToolResult,
    ImportProjectToolResult, ListColorSpacesToolResult, ListSamplesToolResult,
    ProjectActionQueuedToolResult, ProjectSettingsTransactionToolResult, RemoveProjectToolResult,
};

use super::EVERY_SURFACE;
use super::worked_examples;
use crate::control_operation::{
    ControlOperation, ControlOperationAgentToolListing, ControlOperationEffect,
    ControlOperationExample, ControlOperationExposure, ControlOperationGroup,
    ControlOperationStability,
};
use crate::control_operation_requests::{
    CreateProjectRequest, DuplicateProjectRequest, ImportProjectRequest, ListSamplesRequest,
    OneProjectByItsDirectoryRequest, OpenOrReloadProjectRequest, RenameProjectRequest,
    SetProjectCoverRequest, SetProjectDescriptionRequest, SetProjectOcioRequest,
};

/// `open_project`: queue the open of a project: it is loaded, every comp of it, and runs.
pub struct OpenProject;

impl ControlOperation for OpenProject {
    type Request = OpenOrReloadProjectRequest;
    type Result = ProjectActionQueuedToolResult;
    const METHOD_NAME: &'static str = "open_project";
    const ONE_LINE_DOC: &'static str =
        "Queue the open of a project: it is loaded, every comp of it, and runs.";
    const AGENT_USAGE_NOTE: &'static str = "Open the project in `project_directory`: queue its open on its own project action queue and answer at once with the action's id as `action`. The open reads its `tatolab-project.json` and each comp asset's graph document, makes the project's `.venv` with the uv the runtime carries when its `.venv/bin/python` does not run — however long uv takes — then loads the project as one unit under its project id, `<project>-project-<hash>`, the hash over the project's UUID, each top-level comp placed in it, and starts it on the clock its `tatolab-project.json` names, asking the user for a camera or microphone a node of it claims, recording the project running or failed: a comp whose graph document does not read is left out, with why, while the project's other comps run; a load that is refused, with its reason, and a `.venv` uv cannot make — uv's own words — fail the project; a project whose start is refused is held loaded and started again by itself, as any refused start is. An open project runs: nothing else starts it, and nothing stops it short of `close_project`. Once it is done, `graph`, every graph edit and the node catalog answer for each comp of it. The project stays open across the runtime's restarts until `close_project`, and is loaded running at the runtime's next start. It opens a project that was never opened, one `close_project` closed, and one that failed, retrying it. Given `from_scratch`, it first brings the project to this runtime from nothing: before the open is queued, its modules become imports, as one transaction by the runtime: each `tatolab-*` module its `pyproject.toml` requires from an index, `tatolab-sdk` aside, is imported from that module's archive on get.tatolab.com, which takes the requirement out, and each import of such an archive moves to its module's archive, each the newest release up to this runtime's version whose archive fetches, a module with no such archive, or an import edited since its copy, left as it is; then each other import the project records is copied again from where it was copied from, as `update_dependency` copies it and by the runtime as its author, one edited since its copy or whose source is gone left as it is; with `remove_unrecorded_import_folders`, each folder under `imports/` the project file records no import in is moved to this machine's Trash; its first-party packages are locked at this runtime's version, whatever an earlier move or its undo left; its `.venv` is removed and made again; and once that is done the project is recorded updated with this runtime's version, which `list_assets` answers as `project_runtime_version_last_updated_with`. A step of it that fails fails the project in its own words and leaves that record as it was; a record that cannot be written is only warned of in the runtime's log. One project's actions run one at a time, in the order they were queued; different projects' run side by side. Follow the action with `describe_project_action`, the project with `list_open_projects` — `preparing`, with the action and its `step`, until it ends — and its records with `logs` given `action`. A directory that does not exist or holds no `tatolab-project.json` fails the action, never the call. Refused, with nothing queued: a `project_directory` that is not absolute, and a project open once its queued actions run, which `reload_project` refreshes, and `remove_unrecorded_import_folders` without `from_scratch`.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ListedAsATool;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::OPEN_PROJECT);
}

/// `reload_project`: queue a soft reload of an open project from disk.
pub struct ReloadProject;

impl ControlOperation for ReloadProject {
    type Request = OpenOrReloadProjectRequest;
    type Result = ProjectActionQueuedToolResult;
    const METHOD_NAME: &'static str = "reload_project";
    const ONE_LINE_DOC: &'static str = "Queue a soft reload of an open project from disk.";
    const AGENT_USAGE_NOTE: &'static str = "Softly reload the open project in `project_directory` from disk: queue the load on its project action queue and answer at once with the action's id as `action`. It re-reads every comp asset's graph document. While the project's node code — its `.py` files, `pyproject.toml`, `uv.lock` and views' `tatolab_view.json` — is as it was at the project's load, the project stays loaded and each comp's graph is brought to its document in place, each node matched by its UUID, so only the nodes and links that changed change; when all that changed in it is `.py` files that declare shader nodes and nothing else, and that no other file of the project names, the project stays loaded too, each node of theirs replaced by one drawing with the shader as saved; otherwise the project is loaded again under its same id. A comp whose graph document is gone is unloaded and forgotten, a failed project is loaded again, and the project's `.venv` is synced only when its dependency files changed or its `.venv/bin/python` does not run. Given `from_scratch`, it brings the project to this runtime from nothing first, as `open_project` given it does, and loads the project again whatever its node code. `tatolab dev` asks for it on each save. A hard reload, which starts the project from scratch, is `close_project` then `open_project`. Follow it as `open_project`'s open. Refused, with nothing queued: a `project_directory` that is not absolute, and a project that is not open, which `open_project` opens, and `remove_unrecorded_import_folders` without `from_scratch`.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::RELOAD_PROJECT);
}

/// `close_project`: queue the close of an open project: it is unloaded and stays closed until it is opened.
pub struct CloseProject;

impl ControlOperation for CloseProject {
    type Request = OneProjectByItsDirectoryRequest;
    type Result = ProjectActionQueuedToolResult;
    const METHOD_NAME: &'static str = "close_project";
    const ONE_LINE_DOC: &'static str =
        "Queue the close of an open project: it is unloaded and stays closed until it is opened.";
    const AGENT_USAGE_NOTE: &'static str = "Close the open project in `project_directory`: queue the close on its project action queue and answer at once with the action's id as `action`. Once the project's earlier actions have run, it ends the project — every node, device claim and its clock torn down — unloads it, forgets its function-node state, and records it closed, so the runtime leaves the project unloaded across its restarts until `open_project` opens it again. It deletes nothing: the project's files, its `.venv` and what uv synced into it stay. Closing is how a project stops: told to stop a project, close it, and `open_project` runs it again from scratch. It is `closing` in `list_open_projects` until it ends, then `closed`; follow it with `describe_project_action`. The project's record carries the close until it has run, so a runtime crash finishes it at the next start. Refused, with nothing queued: a `project_directory` that is not absolute, and a project that is not open once its queued actions run.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ListedAsATool;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::CLOSE_PROJECT);
}

/// `remove_project`: queue the removal of a project from the runtime: it is unloaded and its record forgotten.
pub struct RemoveProject;

impl ControlOperation for RemoveProject {
    type Request = OneProjectByItsDirectoryRequest;
    type Result = RemoveProjectToolResult;
    const METHOD_NAME: &'static str = "remove_project";
    const ONE_LINE_DOC: &'static str =
        "Queue the removal of a project from the runtime: it is unloaded and its record forgotten.";
    const AGENT_USAGE_NOTE: &'static str = "Queue the removal of the whole project in `project_directory` on its project action queue and answer at once with the action's id as `action`: once the project's earlier actions have run, it unloads the project and forgets its record, so the runtime no longer re-loads it, and deletes no file. `delete_comp` takes one comp out of an open project. The project is `closing` in `list_open_projects` until it ends; follow it with `describe_project_action`. Refused, with nothing queued: a `project_directory` that is not absolute, and a project the runtime holds no record of.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::REMOVE_PROJECT);
}

/// `rename_project`: rename a project, as one transaction on its history.
pub struct RenameProject;

impl ControlOperation for RenameProject {
    type Request = RenameProjectRequest;
    type Result = ProjectSettingsTransactionToolResult;
    const METHOD_NAME: &'static str = "rename_project";
    const ONE_LINE_DOC: &'static str = "Rename a project, as one transaction on its history.";
    const AGENT_USAGE_NOTE: &'static str = "Rename a project, as one transaction by `author` on its history that undoes like any edit: its `name` in `tatolab-project.json` changes, and its UUID, its folder and its project id stay as they are. Answers how people see the project now, with the `transaction` and `commit`. Refused for a blank name.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::RENAME_PROJECT);
}

/// `set_project_description`: describe a project, or clear its description, as one transaction on its history.
pub struct SetProjectDescription;

impl ControlOperation for SetProjectDescription {
    type Request = SetProjectDescriptionRequest;
    type Result = ProjectSettingsTransactionToolResult;
    const METHOD_NAME: &'static str = "set_project_description";
    const ONE_LINE_DOC: &'static str =
        "Describe a project, or clear its description, as one transaction on its history.";
    const AGENT_USAGE_NOTE: &'static str = "Describe a project, or clear its description, as one transaction by `author` on its history that undoes like any edit: its `description` in `tatolab-project.json`, served by `list_assets` as `project_description`. Answers how people see the project now, with the `transaction` and `commit`.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::SET_PROJECT_DESCRIPTION);
}

/// `set_project_cover`: give a project a cover, or take it away, as one transaction on its history.
pub struct SetProjectCover;

impl ControlOperation for SetProjectCover {
    type Request = SetProjectCoverRequest;
    type Result = ProjectSettingsTransactionToolResult;
    const METHOD_NAME: &'static str = "set_project_cover";
    const ONE_LINE_DOC: &'static str =
        "Give a project a cover, or take it away, as one transaction on its history.";
    const AGENT_USAGE_NOTE: &'static str = "Give a project a cover, or take it away, as one transaction by `author` on its history that undoes like any edit: its `cover` in `tatolab-project.json` names a media asset the project holds by its UUID, served by `list_assets` as `project_cover`. An image a person picks, or a frame a viewer showed, is first imported with `import_asset` and then named here; the asset cannot be deleted while it is the cover. Answers how people see the project now, with the `transaction` and `commit`. Refused for an asset the project does not hold, or one that is not a media asset.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::SET_PROJECT_COVER);
}

/// `set_project_ocio`: name the OpenColorIO setup a project takes its color from, or take
/// OCIO's ACES studio setup again, as one transaction on its history.
pub struct SetProjectOcio;

impl ControlOperation for SetProjectOcio {
    type Request = SetProjectOcioRequest;
    type Result = ProjectSettingsTransactionToolResult;
    const METHOD_NAME: &'static str = "set_project_ocio";
    const ONE_LINE_DOC: &'static str = "Name the OpenColorIO setup a project takes its color from, or take OCIO's ACES studio setup again, as one transaction on its history.";
    const AGENT_USAGE_NOTE: &'static str = "Name the OpenColorIO setup the project takes its color spaces, displays, views and looks from, as `ocio`, one transaction by `author` on its history that undoes like any edit, saved in the project's `tatolab-project.json`: one of OCIO's built-in setups by its `ocio://` name, or an `.ocio` file by its path inside the project, such as `color/studio.ocio`; `null` or blank takes OCIO's ACES studio setup again. Every running Color transform and Output transform of the project that names no setup of its own draws with the new one from its next frame, without restarting; one whose setup does not open says why and hands nothing on. `list_color_spaces` answers what the setup offers. Answers how people see the project now, with `project_ocio`, the `transaction` and the `commit`. Refused for a path that leaves the project, such as `../studio.ocio` or an absolute one, and for a path inside it that holds no file.";
    const SINCE_CONTRACT_VERSION: u32 = 6;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::SET_PROJECT_OCIO);
}

/// `list_color_spaces`: the color spaces, displays, views and looks of the OpenColorIO setup a
/// project takes its color from.
pub struct ListColorSpaces;

impl ControlOperation for ListColorSpaces {
    type Request = OneProjectByItsDirectoryRequest;
    type Result = ListColorSpacesToolResult;
    const METHOD_NAME: &'static str = "list_color_spaces";
    const ONE_LINE_DOC: &'static str = "List the color spaces, displays, views and looks of the OpenColorIO setup a project takes its color from.";
    const AGENT_USAGE_NOTE: &'static str = "List what the OpenColorIO setup the project takes its color from offers, read in the project's own interpreter: `ocio`, the setup the project names with `set_project_ocio`, or OCIO's ACES studio setup by its `ocio://` name where it names none; each color space under `color_spaces` with its `name`, the `category` OCIO sorts it under (such as `ACES` or `Utility`; may be empty), its `encoding` (such as `scene-linear`, `log` or `sdr-video`) and the `aliases` it is also known by; each display under `displays` with the `views` onto it; each look under `looks` with the `process_space` it is applied in; and the `default_display` and `default_view`. These are the names a picture's color space, Color transform's `source`, `destination`, `display`, `view` and `look`, and Output transform's `display` and `view` take. Refused, saying why, where the setup does not open, such as an `.ocio` file that is not one, or where the project's interpreter cannot run.";
    const SINCE_CONTRACT_VERSION: u32 = 6;
    const STABILITY: ControlOperationStability = ControlOperationStability::Experimental;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::LIST_COLOR_SPACES);
}

/// `duplicate_project`: duplicate a project into a folder that does not exist yet, as a project of its own.
pub struct DuplicateProject;

impl ControlOperation for DuplicateProject {
    type Request = DuplicateProjectRequest;
    type Result = DuplicateProjectToolResult;
    const METHOD_NAME: &'static str = "duplicate_project";
    const ONE_LINE_DOC: &'static str =
        "Duplicate a project into a folder that does not exist yet, as a project of its own.";
    const AGENT_USAGE_NOTE: &'static str = "Duplicate a project into `into`, a folder that does not exist yet, as a project of its own: every file a copy of it carries, its `imports/` included, and its whole history, so its edits can still be undone in the copy, under a new project UUID and the name `<name> copy`, the duplicate recorded as a commit on its history by `author`. Its `.venv` and the rest of its `.tatolab/` stay behind, and the duplicate is not opened: `open_project` opens it. Answers the duplicate's `project_directory`, `project`, `project_name` and `commit`. Refused, nothing left at `into`, for a relative `into`, one that exists, and one inside the project.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::DUPLICATE_PROJECT);
}

/// `delete_project`: queue the deletion of a whole project.
pub struct DeleteProject;

impl ControlOperation for DeleteProject {
    type Request = OneProjectByItsDirectoryRequest;
    type Result = DeleteProjectToolResult;
    const METHOD_NAME: &'static str = "delete_project";
    const ONE_LINE_DOC: &'static str = "Queue the deletion of a whole project.";
    const AGENT_USAGE_NOTE: &'static str = "Delete the whole project in `project_directory`: queue its deletion on its project action queue and answer at once with the action's id as `action` beside the `project_directory`. Once the project's earlier actions have run, it unloads the project and forgets its record, as `remove_project` does, then moves the project's folder to this machine's Trash, from which its owner can put it back. It is `closing` in `list_open_projects` until it ends; follow it with `describe_project_action`, which answers `failed` with why when the folder could not be moved. Refused, with nothing queued: a `project_directory` that is not absolute, and a folder holding no `tatolab-project.json`.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Destroys;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::DELETE_PROJECT);
}

/// `import_project`: import a project from an archive into a folder that does not exist yet.
pub struct ImportProject;

impl ControlOperation for ImportProject {
    type Request = ImportProjectRequest;
    type Result = ImportProjectToolResult;
    const METHOD_NAME: &'static str = "import_project";
    const ONE_LINE_DOC: &'static str =
        "Import a project from an archive into a folder that does not exist yet.";
    const AGENT_USAGE_NOTE: &'static str = "Make a new project in `project_directory` from the `.zip` of a project at `source`, as a Marketplace entry or a GitHub archive is handed over. Its files are unpacked as `add_dependency` copies a zip — every file its history would record and every asset, its `imports/` included, never a hidden folder such as its `.tatolab/`, a cache, a Python virtual environment or a symbolic link — under a new project UUID of its own, so the same zip imported twice makes two projects, and committed by `author` as the first commit of a history of its own. Nothing reaches the network and nothing runs: `open_project` opens it running. Answers the new `project_directory`, its `project` UUID, its `name` and the `commit`. Refused, nothing left behind, for a relative path, a `source` that is a folder or no zip archive, a zip holding no `tatolab-project.json` or no project UUID in it, naming what is missing, or a `project_directory` that already exists.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::IMPORT_PROJECT);
}

/// `create_project`: queue the creation of a project from the starter or a sample.
pub struct CreateProject;

impl ControlOperation for CreateProject {
    type Request = CreateProjectRequest;
    type Result = CreateProjectToolResult;
    const METHOD_NAME: &'static str = "create_project";
    const ONE_LINE_DOC: &'static str =
        "Queue the creation of a project from the starter or a sample.";
    const AGENT_USAGE_NOTE: &'static str = "Create a project — the one `tatolab new` creates: the starter, its `tatolab-project.json`, one comp asset `comps/main.comp.json` holding the test pattern's one source, `pyproject.toml`, `.python-version` and `.gitignore`, or, given a `sample` that `list_samples` lists, a copy of that sample project under a new project UUID — committed as the first commit of the project's history, in `project_directory`, or with none in a folder `<adjective>-<noun>` drawn under `~/tatolab-projects`, and queue its open, answering at once with the action's id as `action`, the project id it runs under as `project_id`, and the resolved `project_directory`. The action writes the project's files, then opens it as `open_project` does — reads its graph documents, makes its `.venv`, however long uv takes, and starts it — the project named after its folder. A directory already holding a file the create writes fails the action with nothing written. Follow it with `describe_project_action` and `logs`; the project is recorded and re-loaded whenever the runtime starts, so a later session finds it in `list_open_projects`. Refused only for a `sample` the runtime unit does not carry, naming the ones it does, a relative `project_directory`, one that cannot be created, or, with none, a `HOME` that is unset or not absolute or a draw that finds no free folder.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::Changes;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::CREATE_PROJECT);
}

/// `list_samples`: list the sample projects a new project can be created from.
pub struct ListSamples;

impl ControlOperation for ListSamples {
    type Request = ListSamplesRequest;
    type Result = ListSamplesToolResult;
    const METHOD_NAME: &'static str = "list_samples";
    const ONE_LINE_DOC: &'static str =
        "List the sample projects a new project can be created from.";
    const AGENT_USAGE_NOTE: &'static str = "List the sample projects the runtime unit carries at its own version, each by the `name` `create_project`'s `sample` takes, its `title` and a `summary` of what it shows, in name order: none for a runtime run outside a runtime unit.";
    const SINCE_CONTRACT_VERSION: u32 = 1;
    const STABILITY: ControlOperationStability = ControlOperationStability::Stable;
    const GROUP: ControlOperationGroup = ControlOperationGroup::Project;
    const EXPOSURES: &'static [ControlOperationExposure] = EVERY_SURFACE;
    const EFFECT: ControlOperationEffect = ControlOperationEffect::ReadsOnly;
    const AGENT_TOOL_LISTING: ControlOperationAgentToolListing =
        ControlOperationAgentToolListing::ReachedThroughCallOperation;
    const EXAMPLE: Option<ControlOperationExample> = Some(worked_examples::LIST_SAMPLES);
}
