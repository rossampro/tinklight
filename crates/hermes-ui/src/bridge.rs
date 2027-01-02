use crate::state::ProviderUsageCard;
use hermes_gateway::{ConnectionState as WsState, InboundServerRequest, SavedConnection};
use hermes_protocol::{
    CommandsCatalogResult, GatewayEventEnvelope, GroupRoom, GroupRoomEvent,
    GroupsCapabilitiesResult, GroupsStateResult, ModelOptionsResult, ProfileRow,
    ProfilesDescribeResult, ProjectMembershipEdit, ProjectRow, SessionCreateResult,
    SessionListRow, SessionResumeResult, SubagentListResult,
};
use serde_json::Value;

/// Available Tinklight update discovered from GitHub Releases.
#[derive(Debug, Clone)]
pub struct AppUpdateInfo {
    pub version: String,
    pub tag: String,
    pub html_url: String,
    pub linux_tarball_url: Option<String>,
    pub sha256sums_url: Option<String>,
}

/// Map a file extension to a GPUI `ImageFormat` for thumbnail previews.
pub fn image_format_from_ext(ext: &str) -> Option<gpui::ImageFormat> {
    match ext.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        "png" => Some(gpui::ImageFormat::Png),
        "jpg" | "jpeg" => Some(gpui::ImageFormat::Jpeg),
        "webp" => Some(gpui::ImageFormat::Webp),
        "gif" => Some(gpui::ImageFormat::Gif),
        "bmp" => Some(gpui::ImageFormat::Bmp),
        _ => None,
    }
}

/// Cached `Arc<gpui::Image>` wrapper (`Send + Sync`) with a lightweight `Debug` impl so
/// `PendingAttachment` and `AppCommand` remain `Debug + Send`.
#[derive(Clone)]
pub struct CachedImagePreview(pub std::sync::Arc<gpui::Image>);

impl std::fmt::Debug for CachedImagePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CachedImagePreview(..)")
    }
}

/// Pending composer attachment: either a local path or raw pasted clipboard image bytes.
#[derive(Debug, Clone)]
pub enum PendingAttachment {
    FilePath(String),
    PastedImage {
        name: String,
        ext: String,
        bytes: Vec<u8>,
        preview: Option<CachedImagePreview>,
    },
}

impl PendingAttachment {
    pub fn pasted_image(name: String, ext: String, bytes: Vec<u8>) -> Self {
        let preview = image_format_from_ext(&ext).map(|fmt| {
            CachedImagePreview(std::sync::Arc::new(gpui::Image::from_bytes(
                fmt,
                bytes.clone(),
            )))
        });
        Self::PastedImage {
            name,
            ext,
            bytes,
            preview,
        }
    }

    pub fn display_name(&self) -> String {
        match self {
            Self::FilePath(path) => std::path::Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path)
                .to_string(),
            Self::PastedImage { name, .. } => name.clone(),
        }
    }

    pub fn image_source(&self) -> Option<gpui::ImageSource> {
        match self {
            Self::PastedImage { preview, .. } => preview
                .as_ref()
                .map(|p| gpui::ImageSource::Image(p.0.clone())),
            Self::FilePath(path) => {
                let p = std::path::Path::new(path);
                let ext = p.extension().and_then(|s| s.to_str())?;
                image_format_from_ext(ext)?;
                p.is_file()
                    .then(|| gpui::ImageSource::from(p.to_path_buf()))
            }
        }
    }

    pub fn local_path(&self) -> Option<std::path::PathBuf> {
        match self {
            Self::FilePath(path) => Some(std::path::PathBuf::from(path)),
            Self::PastedImage { .. } => None,
        }
    }

    pub fn is_visual_image(&self) -> bool {
        self.image_source().is_some()
    }
}

/// Commands sent from GPUI view actions to the background Tokio gateway supervisor.
#[derive(Debug)]
pub enum AppCommand {
    Reconnect,
    SwitchConnection {
        connection: SavedConnection,
        token: Option<String>,
    },
    SignInRemoteGateway {
        connection: SavedConnection,
    },
    SignOutRemoteGateway {
        connection: SavedConnection,
    },
    TestConnection {
        connection: SavedConnection,
        token: Option<String>,
    },
    FetchCloudMachines,
    RefreshCloudMachines {
        account_id: String,
    },
    StartCloudMachine {
        account_id: String,
        machine_id: String,
    },
    CreateSession {
        profile: String,
        initial_prompt: Option<String>,
        attachments: Vec<PendingAttachment>,
        reply_to: Option<Value>,
        project_id: Option<String>,
        cwd: Option<String>,
    },
    RefreshProjects {
        profile: String,
    },
    CreateProject {
        profile: String,
        name: String,
        primary_path: Option<String>,
        assign_session: Option<String>,
    },
    RenameProject {
        profile: String,
        project_id: String,
        name: String,
    },
    DeleteProject {
        profile: String,
        project_id: String,
    },
    AddProjectFolder {
        profile: String,
        project_id: String,
        path: String,
    },
    SetSessionProject {
        profile: String,
        session_id: String,
        membership: ProjectMembershipEdit,
        revision: u64,
    },
    SetSessionUnread {
        profile: String,
        session_id: String,
        unread: bool,
        revision: u64,
    },
    ResumeSession {
        profile: String,
        session_id: String,
    },
    ArchiveSession {
        profile: String,
        session_id: String,
        revision: u64,
        generation: u64,
    },
    DeleteSession {
        profile: String,
        session_id: String,
        revision: u64,
        generation: u64,
    },
    CreateSessionAndSlash {
        profile: String,
        command: String,
    },
    SubmitPrompt {
        profile: String,
        session_id: String,
        text: String,
        attachments: Vec<PendingAttachment>,
        queued: bool,
        reply_to: Option<Value>,
        goal_resume: Option<String>,
        api_text: Option<String>,
    },
    RespondConnectionRequest {
        profile: String,
        session_id: String,
        op_id: String,
        result: Value,
    },
    ReissueConnectionTarget {
        profile: String,
        session_id: String,
        name: String,
    },
    SteerQueued {
        profile: String,
        session_id: String,
        admission_id: String,
        text: Option<String>,
    },
    CancelQueued {
        profile: String,
        session_id: String,
        admission_id: String,
    },
    ReplaceQueued {
        profile: String,
        session_id: String,
        admission_id: String,
        text: String,
    },
    LiveSteerOrRedirect {
        profile: String,
        session_id: String,
        execution_generation: u64,
        text: String,
        attachments: Vec<PendingAttachment>,
        redirect: bool,
        optimistic_msg_id: Option<String>,
    },
    SetBusyMode {
        profile: String,
        session_id: String,
        mode: String,
    },
    SetYoloMode {
        profile: String,
        session_id: String,
        enabled: bool,
    },
    ResolveUnknown {
        profile: String,
        session_id: String,
        admission_id: String,
        execution_generation: u64,
    },
    ResumeQueue {
        profile: String,
        session_id: String,
    },
    SessionControlAction {
        profile: String,
        session_id: String,
        action: String,
        args: Option<Value>,
    },
    FetchContextBreakdown {
        profile: String,
        session_id: String,
    },
    MoveWorkspace {
        profile: String,
        session_id: String,
        cwd: String,
    },
    ReactMessage {
        profile: String,
        session_id: String,
        row_id: i64,
        emoji: String,
    },
    SubmitSideAgent {
        profile: String,
        session_id: String,
        text: String,
        attachments: Vec<PendingAttachment>,
        background: bool,
    },
    SaveApprovalRule {
        profile: String,
        session_id: String,
        request_id: String,
    },
    ReplayEventsSince {
        profile: String,
        session_id: String,
        last_sequence: u64,
        replay_epoch: Option<String>,
    },
    FetchSessionControls {
        profile: String,
        session_id: String,
    },
    InterruptSession {
        profile: String,
        session_id: String,
        execution_generation: u64,
    },
    RespondApproval {
        profile: String,
        session_id: String,
        execution_generation: u64,
        prompt_id: String,
        choice: String,
        include: Option<Vec<u64>>,
    },
    RespondClarify {
        profile: String,
        session_id: String,
        execution_generation: u64,
        prompt_id: String,
        answer: String,
    },
    MutateModel {
        profile: String,
        session_id: String,
        provider: String,
        model: String,
        revision: u64,
        generation: u64,
    },
    MutateReasoning {
        profile: String,
        session_id: String,
        effort: String,
        revision: u64,
        generation: u64,
    },
    SetShowThinking {
        profile: String,
        session_id: Option<String>,
        show: bool,
    },
    MutateBranch {
        profile: String,
        session_id: String,
        through_message_id: Option<i64>,
        title: Option<String>,
        revision: u64,
        generation: u64,
    },
    MutateRewind {
        profile: String,
        session_id: String,
        target_message_id: i64,
        restore_text: String,
        revision: u64,
        generation: u64,
    },
    MutateCompress {
        profile: String,
        session_id: String,
        focus: Option<String>,
        revision: u64,
        generation: u64,
    },
    MutateRename {
        profile: String,
        session_id: String,
        title: String,
        revision: u64,
    },
    SlashExec {
        profile: String,
        session_id: String,
        command: String,
    },
    RefreshSessions {
        profile: String,
    },
    LoadMoreSessions {
        profile: String,
        limit: u32,
    },
    FetchArchivedSessions {
        profile: String,
    },
    UnarchiveSession {
        profile: String,
        session_id: String,
    },
    FetchCron,
    TriggerCron {
        job_id: String,
        profile: Option<String>,
    },
    CreateCron {
        name: String,
        schedule: String,
        prompt: String,
        profile: Option<String>,
        deliver: Option<String>,
    },
    UpdateCron {
        job_id: String,
        profile: Option<String>,
        name: String,
        schedule: String,
        prompt: String,
        deliver: Option<String>,
    },
    FetchCronDeliveryTargets {
        profile: String,
    },
    FetchCronRuns {
        job_id: String,
        profile: String,
    },
    ToggleCron {
        job_id: String,
        paused: bool,
        profile: Option<String>,
    },
    DeleteCron {
        job_id: String,
        profile: Option<String>,
    },
    SaveProviderKey {
        slug: String,
        api_key: String,
    },
    DisconnectProvider {
        slug: String,
    },
    FetchSkills {
        profile: String,
    },
    ReloadSkills {
        profile: String,
    },
    ToggleSkill {
        profile: String,
        name: String,
        path: Option<String>,
        enabled: bool,
    },
    // Capabilities Hub (MCP + Toolsets/Plugins)
    FetchMcpServers {
        profile: String,
    },
    ToggleMcpServer {
        profile: String,
        name: String,
        enabled: bool,
    },
    TestMcpServer {
        profile: String,
        name: String,
        refresh: bool,
    },
    AddMcpServer {
        profile: String,
        name: String,
        command_or_url: String,
        args: String,
    },
    DeleteMcpServer {
        profile: String,
        name: String,
    },
    FetchToolsets {
        profile: String,
    },
    ToggleToolset {
        profile: String,
        name: String,
        enabled: bool,
    },
    // Local Models & llama.cpp server
    FetchLocalModels {
        profile: String,
    },
    LocalServerAction {
        profile: String,
        action: String,
    },
    InstallLocalRuntime {
        profile: String,
        backend: Option<String>,
    },
    QuickstartLocalModels {
        profile: String,
        model_id: Option<String>,
    },
    DownloadLocalModel {
        profile: String,
        model_id: String,
    },
    ControlLocalDownload {
        profile: String,
        job_id: String,
        action: String,
    },
    ActivateLocalModel {
        profile: String,
        model_id: String,
    },
    EjectLocalModel {
        profile: String,
        model_id: String,
    },
    DeleteLocalModel {
        profile: String,
        model_id: String,
    },
    SearchHfModels {
        profile: String,
        query: String,
    },
    ListHfRepoFiles {
        profile: String,
        repo: String,
    },
    DownloadBrowsedModel {
        profile: String,
        repo: String,
        paths: Vec<String>,
    },
    SideloadLocalModel {
        profile: String,
        path: String,
    },
    PollLocalModelsJobs {
        profile: String,
    },
    // Settings Depth (Config & Routing, Env & Custom Endpoints, Backup & Import)
    FetchConfigAndRouting {
        profile: String,
    },
    UpdateConfigPatch {
        profile: String,
        patch: Value,
    },
    SelectDelegationBackend {
        profile: String,
        backend: String,
    },
    FetchEnvAndEndpoints {
        profile: String,
    },
    SaveEnvVar {
        profile: String,
        key: String,
        value: String,
    },
    DeleteEnvVar {
        profile: String,
        key: String,
    },
    UpsertCustomEndpoint {
        profile: String,
        name: String,
        base_url: String,
        model: String,
        api_key: Option<String>,
        make_default: bool,
    },
    ValidateCustomEndpoint {
        profile: String,
        name: String,
        base_url: String,
        model: String,
        api_key: Option<String>,
    },
    ActivateCustomEndpoint {
        profile: String,
        endpoint_id: String,
    },
    DeleteCustomEndpoint {
        profile: String,
        endpoint_id: String,
    },
    ExportActiveSession {
        profile: String,
        session_id: String,
        dest_path: String,
    },
    ImportSessionFile {
        profile: String,
        source_path: String,
    },
    PackProfileBackup {
        profile: String,
    },
    // Inbox, Webhooks, Command Center
    FetchInbox {
        profile: String,
    },
    MarkInboxRead {
        profile: String,
        session_id: String,
        unread: bool,
    },
    FetchWebhooks {
        profile: String,
    },
    EnableWebhooks {
        profile: String,
    },
    CreateWebhook {
        profile: String,
        name: String,
        events: Vec<String>,
        prompt: String,
        deliver: String,
    },
    ToggleWebhook {
        profile: String,
        name: String,
        enabled: bool,
    },
    DeleteWebhook {
        profile: String,
        name: String,
    },
    FetchCommandCenter {
        profile: String,
        days: u32,
        log_file: String,
    },
    RestartGateway {
        profile: String,
    },
    DeleteEmptySessions {
        profile: String,
    },
    PruneOldSessions {
        profile: String,
        older_than_days: u32,
        dry_run: bool,
    },
    // Voice (STT, TTS, Live Voice)
    FetchVoiceStatus {
        profile: String,
    },
    SetVoiceChatMode {
        profile: String,
        mode: String,
    },
    SetVoiceTtsLease {
        profile: String,
        active: bool,
    },
    SetVoiceSttLease {
        profile: String,
        active: bool,
    },
    TranscribeAudioWav {
        profile: String,
        wav_bytes: Vec<u8>,
        auto_send: bool,
    },
    SpeakText {
        profile: String,
        text: String,
    },
    StopAudioPlayback,
    // Bot Mode Live Screen
    FetchScreenStatus {
        profile: String,
    },
    FetchScreenThumbnail {
        profile: String,
    },
    StartBotScreen {
        profile: String,
    },
    StopBotScreen {
        profile: String,
        force: bool,
    },
    AcquireScreenLease {
        profile: String,
    },
    ReleaseScreenLease {
        profile: String,
        viewer_id: String,
    },
    FetchMessaging {
        profile: String,
    },
    ToggleMessagingPlatform {
        profile: String,
        platform_id: String,
        enabled: bool,
    },
    TestMessagingPlatform {
        profile: String,
        platform_id: String,
    },
    ApprovePairing {
        profile: String,
        platform: String,
        request_id: String,
    },
    RevokePairing {
        profile: String,
        platform: String,
        user_id: String,
    },
    FetchAccountStatus,
    FetchProviderUsage {
        profile: String,
        days: u32,
    },
    RedeemCodexReset {
        profile: String,
        force: bool,
    },
    // Wave 2: Skills Hub, OAuth, Server Search, Rollback Diff, Memory & Learning
    FetchSkillsHub {
        profile: String,
    },
    SearchSkillsHub {
        profile: String,
        query: String,
    },
    PreviewSkillHub {
        profile: String,
        identifier: String,
    },
    ScanSkillHub {
        profile: String,
        identifier: String,
    },
    FetchSkillContent {
        profile: String,
        name: String,
    },
    SetSkillLocked {
        profile: String,
        name: String,
        locked: bool,
    },
    InstallSkillHub {
        profile: String,
        identifier: String,
    },
    UninstallSkillHub {
        profile: String,
        name: String,
    },
    UpdateSkillsHub {
        profile: String,
    },
    FetchOAuthProviders {
        profile: String,
    },
    StartOAuthLogin {
        profile: String,
        provider_id: String,
    },
    SubmitOAuthCode {
        profile: String,
        provider_id: String,
        session_id: String,
        code: String,
    },
    DisconnectOAuth {
        profile: String,
        provider_id: String,
    },
    RefreshProviderAuth {
        profile: String,
        provider: String,
    },
    StartMcpOAuth {
        profile: String,
        server_name: String,
    },
    SearchSessionsRemote {
        profile: String,
        query: String,
    },
    FetchRollbackDiff {
        profile: String,
        session_id: String,
    },
    FetchMemoryLearning {
        profile: String,
    },
    ResetMemory {
        profile: String,
        target: String,
    },
    SetCuratorPaused {
        profile: String,
        paused: bool,
    },
    RunCuratorNow {
        profile: String,
    },
    FetchLearningNode {
        profile: String,
        id: String,
    },
    SaveLearningNode {
        profile: String,
        id: String,
        content: String,
    },
    DeleteLearningNode {
        profile: String,
        id: String,
    },
    // Wave 3: Remote FS, Routines Blueprints, Kanban Multi-Board & Task Editor,
    // Ops Diagnostics, Backup Restore
    ListRemoteFs {
        profile: String,
        path: String,
    },
    ReadRemoteFile {
        profile: String,
        path: String,
    },
    WriteRemoteFile {
        profile: String,
        path: String,
        content: String,
    },
    CreateRemoteFsEntry {
        profile: String,
        path: String,
        is_dir: bool,
    },
    DeleteRemoteFsEntry {
        profile: String,
        path: String,
    },
    FetchCronBlueprints {
        profile: String,
    },
    FetchKanbanBoards,
    CreateKanbanBoard {
        name: String,
    },
    DeleteKanbanBoard {
        slug: String,
    },
    DispatchKanban {
        board: String,
    },
    FetchKanbanTaskDetail {
        board: String,
        task_id: String,
    },
    AddKanbanComment {
        board: String,
        task_id: String,
        body: String,
    },
    ReassignKanbanTask {
        board: String,
        task_id: String,
        profile: String,
    },
    ReclaimKanbanTask {
        board: String,
        task_id: String,
    },
    UpdateKanbanTask {
        board: String,
        task_id: String,
        title: Option<String>,
        body: Option<String>,
        assignee: Option<String>,
        status: Option<String>,
        priority: Option<u8>,
    },
    RunOpsDoctor {
        profile: String,
    },
    RunSecurityAudit {
        profile: String,
    },
    GenerateDebugShare {
        profile: String,
    },
    FetchBackupArchives {
        profile: String,
    },
    RestoreProfileBackup {
        profile: String,
        archive: String,
    },
    // Wave 4: Onboarding, Updates, Webapp Access, Live Voice
    FetchOnboardingState {
        profile: String,
    },
    StartOnboarding {
        profile: String,
    },
    SkipOnboarding {
        profile: String,
    },
    FetchUpdateStatus {
        profile: String,
    },
    CheckForUpdates {
        profile: String,
    },
    ApplyUpdate {
        profile: String,
    },
    FetchWebappAccess {
        profile: String,
    },
    SetWebappAccessEnabled {
        profile: String,
        enabled: bool,
    },
    RotateWebappToken {
        profile: String,
    },
    StartLiveVoice {
        profile: String,
    },
    StopLiveVoice {
        profile: String,
    },
    StartGptLive {
        profile: String,
        history: Vec<Value>,
    },
    GptLiveSpeak {
        delegation_id: Option<String>,
        text: String,
    },
    GptLiveSetMuted {
        muted: bool,
    },
    GptLiveSkipSpeech,
    StopGptLive,
    SubmitVoiceDelegation {
        profile: String,
        session_id: String,
        text: String,
        voice_context: String,
    },
    OpenCanonicalBotChat {
        profile: String,
    },
    DescribeProfile {
        name: String,
    },
    CreateProfile {
        name: String,
        description: String,
        soul: String,
        model: Option<String>,
        provider: Option<String>,
    },
    ConfigureProfile {
        name: String,
        title: Option<String>,
        color: Option<String>,
        description: Option<String>,
        soul: Option<String>,
        model: Option<String>,
        provider: Option<String>,
        expected_revision: Option<u64>,
    },
    DeleteProfile {
        name: String,
    },
    SetProfileAvatar {
        name: String,
        path: Option<String>,
    },
    FetchGroups,
    CreateGroup {
        name: String,
        members: Vec<String>,
    },
    OpenGroup {
        room_id: String,
    },
    SendGroupMessage {
        room_id: String,
        text: String,
    },
    StopGroup {
        room_id: String,
    },
    DisbandGroup {
        room_id: String,
    },
    FetchKanban {
        board: String,
        include_archived: bool,
    },
    CreateKanbanTask {
        board: String,
        title: String,
        body: Option<String>,
        assignee: Option<String>,
        status: String,
        priority: Option<u8>,
    },
    MoveKanbanTask {
        board: String,
        task_id: String,
        status: String,
    },
    DeleteKanbanTask {
        board: String,
        task_id: String,
    },
    NotifyDesktop {
        title: String,
        body: String,
        profile: Option<String>,
        session_id: Option<String>,
    },
    PopOutSession {
        profile: String,
        session_id: String,
    },
    OpenSessionInTerminal {
        profile: String,
        session_id: String,
        cwd: Option<String>,
    },
    FetchRemoteImage {
        url: String,
    },
    OpenRemoteFile {
        path: String,
        label: String,
    },
    FetchSubagents {
        profile: String,
        session_id: String,
    },
    InterruptSubagent {
        profile: String,
        session_id: String,
        subagent_id: String,
    },
    SteerSubagent {
        profile: String,
        session_id: String,
        subagent_id: String,
        text: String,
    },
    FetchBgProcesses {
        profile: String,
        session_id: String,
    },
    KillBgProcess {
        profile: String,
        session_id: String,
        process_id: String,
    },
    FetchPreviewVault {
        profile: String,
        origin: String,
        request_seq: u64,
    },
    VaultPreviewFill {
        profile: String,
        handle: String,
        target: String,
        label: String,
    },
    UnlockVaultSource {
        profile: String,
        name: String,
        password: String,
        display_name: String,
        origin: String,
        request_seq: u64,
    },
    CheckAppUpdate,
    InstallLinuxUpdate {
        tarball_url: String,
        sha256sums_url: Option<String>,
        tag: String,
    },
    SetTrayAttention {
        pending_approvals: usize,
        unread_count: usize,
        flash: bool,
    },
    UpdateDeviceBridgeConfig {
        mode: hermes_host::DeviceBridgeDefaultMode,
        agent_modes: std::collections::HashMap<String, String>,
    },
    AnswerDeviceAuthorize {
        handle: std::sync::Arc<hermes_gateway::ServerRequestHandle>,
        connection_id: String,
        profile: Option<String>,
        session_id: String,
        decision: String,
        save_agent_mode: Option<String>,
    },
}

/// Updates pushed from the background Tokio gateway supervisor into the GPUI view.
pub enum GatewayUiUpdate {
    State(WsState),
    AttachTimingMs(u64),
    Degraded(String),
    Profiles(Vec<ProfileRow>),
    Sessions {
        profile: String,
        sessions: Vec<SessionListRow>,
        has_more: bool,
    },
    ActiveSessions(std::collections::HashMap<String, String>),
    SessionCreated {
        profile: String,
        result: SessionCreateResult,
        initial_prompt: Option<String>,
    },
    SessionSyncMeta {
        profile: String,
        session_id: String,
        revision: Option<u64>,
        execution_generation: Option<u64>,
    },
    CompressSettled {
        profile: String,
        session_id: String,
        deferred: bool,
        output: Option<String>,
        error: Option<String>,
        revision: Option<u64>,
        execution_generation: Option<u64>,
    },
    PromptQueued {
        profile: String,
        session_id: String,
        admission_id: String,
        text: String,
        can_steer: bool,
        can_replace: bool,
    },
    PromptSteerDisabled {
        profile: String,
        session_id: String,
        admission_id: String,
    },
    SessionControlLoaded {
        profile: String,
        session_id: String,
        control: Value,
    },
    ContextBreakdownLoaded {
        profile: String,
        session_id: String,
        breakdown: Value,
    },
    SessionFlagsLoaded {
        profile: String,
        session_id: String,
        busy_mode: Option<String>,
        yolo: Option<bool>,
        processes: Option<Vec<Value>>,
    },
    WorkspaceMoved {
        profile: String,
        session_id: String,
        cwd: String,
        branch: Option<String>,
    },
    MessageReactionsUpdated {
        profile: String,
        session_id: String,
        row_id: i64,
        reactions: Vec<String>,
    },
    EventsReplayed {
        profile: String,
        session_id: String,
        events: Vec<Value>,
        latest_seq: u64,
        snapshot_required: bool,
    },
    PromptQueueRemoved {
        profile: String,
        session_id: String,
        admission_id: String,
        promoted: bool,
        fallback_text: Option<String>,
    },
    LiveCorrectionReverted {
        profile: String,
        session_id: String,
        message_id: String,
    },
    SubagentsList {
        profile: String,
        session_id: String,
        result: SubagentListResult,
    },
    SessionRewound {
        profile: String,
        session_id: String,
        restore_text: String,
    },
    SessionResumed {
        profile: String,
        result: SessionResumeResult,
    },
    SessionGone {
        session_id: String,
    },
    Models(ModelOptionsResult),
    Catalog(CommandsCatalogResult),
    SlashOutput {
        session_id: String,
        output: String,
    },
    SlashSendPrompt {
        profile: String,
        session_id: String,
        message: String,
        display: Option<String>,
        notice: Option<String>,
        goal_resume: Option<String>,
    },
    SlashPrefill {
        session_id: String,
        message: String,
        notice: Option<String>,
    },
    Event(GatewayEventEnvelope),
    ConnectionOpSettled {
        profile: String,
        session_id: String,
        op_id: String,
    },
    ServerRequest(InboundServerRequest),
    CronData(Value),
    CronDeliveryTargets(Vec<Value>),
    CronRuns {
        job_id: String,
        runs: Vec<Value>,
    },
    ArchivedSessions {
        profile: String,
        sessions: Vec<SessionListRow>,
    },
    SkillsData(Value),
    SkillsNotice(String),
    McpServersData(Value),
    McpTestResult {
        name: String,
        result: Value,
    },
    McpNotice(String),
    ToolsetsData(Value),
    ToolsetsNotice(String),
    LocalModelsSnapshot {
        status: Option<Value>,
        hardware: Option<Value>,
        catalog: Option<Value>,
        jobs: Option<Value>,
        notice: Option<String>,
    },
    LocalModelsJobs(Value),
    LocalModelsNotice(String),
    HfSearchResults {
        query: String,
        hits: Vec<Value>,
    },
    HfRepoFiles {
        repo: String,
        files: Vec<Value>,
    },
    MessagingData(Value),
    PairingData(Value),
    MessagingNotice(String),
    AccountData {
        free_tier: Option<Value>,
        billing: Option<Value>,
    },
    ConnectorsAndVault {
        connectors: Option<Value>,
        vault: Option<Value>,
    },
    PreviewVaultLoaded {
        origin: String,
        request_seq: u64,
        logins: Vec<Value>,
        sources: Vec<Value>,
        error: Option<String>,
    },
    PreviewVaultFillDone {
        target: String,
        label: String,
        success: bool,
        filled_fields: Option<u64>,
        error: Option<String>,
    },
    VaultSourceUnlocked {
        name: String,
        display_name: String,
        origin: String,
        request_seq: u64,
        success: bool,
        error: Option<String>,
    },
    PromptHistory(Vec<String>),
    SettingsNotice(String),
    ConfigAndRoutingData {
        config: Option<Value>,
        delegation: Option<Value>,
        notice: Option<String>,
    },
    EnvAndEndpointsData {
        env_vars: Option<Value>,
        endpoints: Option<Value>,
        notice: Option<String>,
    },
    CustomEndpointValidation(String),
    BackupTransferNotice(String),
    InboxData {
        profile: String,
        items: Vec<Value>,
        unread_count: u64,
        available: bool,
        error: Option<String>,
    },
    WebhooksData(Value),
    WebhookCreatedSecret {
        name: String,
        secret: String,
    },
    CommandCenterData {
        status: Option<Value>,
        analytics: Option<Value>,
        empty_count: Option<u64>,
        logs: Vec<String>,
    },
    OpsNotice(String),
    ClearOpsNotice,
    VoiceStatusData {
        voice_config: Option<Value>,
        live_status: Option<Value>,
        elevenlabs_voices: Vec<Value>,
        gemini_models: Vec<Value>,
    },
    VoiceTranscriptReady {
        text: String,
        provider: Option<String>,
        auto_send: bool,
    },
    VoiceNotice(String),
    VoiceSpeaking(bool),
    ScreenStatusData {
        profile: String,
        status: Option<Value>,
        unavailable: bool,
        error: Option<String>,
    },
    ScreenThumbnailBytes {
        profile: String,
        bytes: Option<Vec<u8>>,
        suppressed: Option<String>,
    },
    ScreenLeaseViewer {
        profile: String,
        viewer_id: Option<String>,
        notice: Option<String>,
    },
    ErrorNotice {
        session_id: Option<String>,
        message: String,
    },
    ProfileDescribed(ProfilesDescribeResult),
    ProfileAvatarBytes {
        name: String,
        mime: String,
        bytes: Vec<u8>,
    },
    RemoteImageLoaded {
        url: String,
        mime: String,
        bytes: Vec<u8>,
    },
    BotStatusNotice(String),
    GroupsCaps(GroupsCapabilitiesResult),
    GroupsList(Vec<GroupRoom>),
    GroupOpened {
        state: GroupsStateResult,
        events: Vec<GroupRoomEvent>,
    },
    GroupSendRestored {
        room_id: String,
        text: String,
        error: String,
    },
    GroupStatusNotice(String),
    KanbanData {
        board: Option<Value>,
        boards: Vec<Value>,
        error: Option<String>,
    },
    KanbanTaskDetail {
        task_id: String,
        detail: Option<Value>,
        log: Option<Value>,
        error: Option<String>,
    },
    SkillsHubLoaded {
        official: Vec<Value>,
        updates: Vec<Value>,
    },
    SkillsHubSearchResults {
        items: Vec<Value>,
    },
    SkillPreviewLoaded {
        id: String,
        content: String,
    },
    SkillScanLoaded {
        id: String,
        summary: String,
    },
    SkillsHubNotice(String),
    OAuthProvidersLoaded(Vec<Value>),
    OAuthFlowStarted {
        provider_id: String,
        session_id: String,
        auth_url: Option<String>,
        user_code: Option<String>,
    },
    OAuthNotice(String),
    RemoteSignInResult {
        connection_id: String,
        ok: bool,
        message: String,
    },
    RemoteSignOutResult {
        connection_id: String,
        ok: bool,
        message: String,
    },
    ConnectionTestResult {
        connection_id: String,
        ok: bool,
        message: String,
    },
    CloudMachinesLoaded {
        data: Option<Value>,
        error: Option<String>,
    },
    McpOAuthNotice(String),
    SessionSearchResults(Vec<SessionListRow>),
    RollbackDiffLoaded {
        stat: Option<String>,
        diff: Option<String>,
        error: Option<String>,
    },
    MemoryLearningLoaded {
        memory: Option<Value>,
        curator: Option<Value>,
        graph: Option<Value>,
    },
    LearningNodeLoaded {
        id: String,
        label: String,
        content: String,
    },
    MemoryNotice(String),
    // Wave 3 updates
    RemoteFsList {
        path: String,
        entries: Vec<Value>,
        error: Option<String>,
    },
    RemoteFileContent {
        path: String,
        content: Option<String>,
        error: Option<String>,
    },
    RemoteFsNotice(String),
    CronBlueprints(Vec<Value>),
    KanbanBoards(Vec<Value>),
    OpsDiagnosticResult {
        kind: String,
        output: String,
        ok: bool,
    },
    BackupArchives(Vec<Value>),
    // Wave 4 updates
    OnboardingStateData(Option<Value>),
    UpdateStatusData {
        data: Option<Value>,
        notice: Option<String>,
    },
    WebappAccessData {
        data: Option<Value>,
        notice: Option<String>,
    },
    LiveVoiceSessionState {
        active: bool,
        notice: Option<String>,
    },
    GptLiveConnected {
        protocol: String,
        notice: Option<String>,
    },
    GptLiveLevel {
        mic: f32,
        speaker: f32,
        speaking: bool,
    },
    GptLiveTranscript {
        speaker: String,
        delta: String,
    },
    GptLiveDelegation {
        delegation_id: String,
        prompt: String,
        voice_context: String,
    },
    GptLiveClosed {
        reason: String,
        fallback_to_chained: bool,
    },
    ProviderUsageLoaded {
        cards: Vec<ProviderUsageCard>,
        checked_at: String,
        notice: Option<String>,
        done: bool,
    },
    DeviceBridgeFacts(hermes_host::DeviceFacts),
    DeviceBridgeStatus {
        remote: bool,
        supported: bool,
    },
    AppUpdateStatus {
        update: Option<AppUpdateInfo>,
        notice: Option<String>,
    },
    ProviderUsageNotice(String),
    FocusQuickEntry,
    FocusSession {
        profile: String,
        session_id: String,
    },
    Projects {
        profile: String,
        projects: Vec<ProjectRow>,
        active_id: Option<String>,
    },
}
