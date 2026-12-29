//! What SaveMem can turn off. Everything here is reversible; undo refuses anything that is not in this file.
//! Service list based on WinRust's plugins/debloat (see NOTICE).

pub struct Service {
    pub name: &'static str,
    pub title: &'static str,
    pub loses: &'static str,
    /// Most people will not miss it.
    pub easy: bool,
}

const fn svc(name: &'static str, title: &'static str, loses: &'static str, easy: bool) -> Service {
    Service { name, title, loses, easy }
}

pub const SERVICES: &[Service] = &[
    svc("DiagTrack", "Telemetry", "You won't notice. It sends usage data to Microsoft.", true),
    svc("dmwappushservice", "Telemetry helper", "You won't notice, unless work or school manages your PC.", true),
    svc("MapsBroker", "Updates for downloaded maps", "Offline maps stop updating by themselves.", true),
    svc("RetailDemo", "Shop demo mode", "You won't notice. Only display PCs in shops use it.", true),
    svc("Fax", "Fax", "You can't send or receive faxes.", true),
    svc("whesvc", "Windows health suggestions", "Windows stops suggesting ways to speed up your PC.", true),
    svc("TrkWks", "Shortcut tracking", "Shortcuts may lose files that you move to another drive.", true),
    svc("WerSvc", "Crash reports", "Windows stops sending crash reports to Microsoft.", true),
    svc("WSAIFabricSvc", "Windows AI features", "You lose features such as Recall and Click to Do.", false),
    svc("DPS", "Problem detection", "Windows troubleshooters stop working.", false),
    svc("WdiServiceHost", "Troubleshooter helper", "Windows troubleshooters stop working.", false),
    svc("WdiSystemHost", "Troubleshooter helper (system)", "Windows troubleshooters stop working.", false),
    svc("WSearch", "Windows Search", "Search in Start, File Explorer and Outlook gets slower or finds less. It frees little memory, because the search window keeps running.", false),
    svc("Spooler", "Printing", "You can't print, or print to PDF.", false),
    svc("XblAuthManager", "Xbox sign-in", "Games and the Xbox app can't sign you in to Xbox.", false),
    svc("XblGameSave", "Xbox cloud saves", "Xbox games stop saving to the cloud.", false),
    svc("XboxNetApiSvc", "Xbox multiplayer", "Xbox multiplayer games can't connect.", false),
    svc("XboxGipSvc", "Xbox accessories", "Some Xbox controllers and headsets stop working.", false),
];

pub struct RegValue {
    pub key: &'static str,
    pub name: &'static str,
    pub data: u32,
}

/// A setting made of one or more DWORD values. `procs`: the programs whose memory it is about.
pub struct Setting {
    pub id: &'static str,
    pub title: &'static str,
    pub loses: &'static str,
    pub values: &'static [RegValue],
    pub procs: &'static [&'static str],
    pub easy: bool,
}

pub const SETTINGS: &[Setting] = &[
    Setting {
        id: "widgets",
        title: "Windows Widgets",
        loses: "You lose the Widgets board and the weather on the taskbar.",
        values: &[RegValue { key: r"HKLM\SOFTWARE\Policies\Microsoft\Dsh", name: "AllowNewsAndInterests", data: 0 }],
        procs: &["Widgets.exe", "WidgetService.exe", "WidgetBoard.exe"],
        easy: true,
    },
    Setting {
        id: "edge-background",
        title: "Edge running while closed",
        loses: "Edge opens a little slower, and says your organization manages it.",
        values: &[
            RegValue { key: r"HKLM\SOFTWARE\Policies\Microsoft\Edge", name: "StartupBoostEnabled", data: 0 },
            RegValue { key: r"HKLM\SOFTWARE\Policies\Microsoft\Edge", name: "BackgroundModeEnabled", data: 0 },
        ],
        procs: &["msedge.exe"],
        easy: true,
    },
    Setting {
        id: "store-background",
        title: "Store apps in the background",
        loses: "Store apps you have closed can't notify you, such as Mail or Alarms.",
        values: &[RegValue { key: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\AppPrivacy", name: "LetAppsRunInBackground", data: 2 }],
        procs: &[],
        easy: false,
    },
    Setting {
        id: "service-grouping",
        title: "A separate process for each service",
        loses: "Windows services share processes, so one crash can take others with it.",
        values: &[RegValue { key: r"HKLM\SYSTEM\CurrentControlSet\Control", name: "SvcHostSplitThresholdInKB", data: 0x400_0000 }],
        procs: &[],
        easy: false,
    },
];

/// Where Windows lists programs that start at sign-in, and where Task Manager notes the ones that are switched off.
pub struct RunKey {
    /// Goes in front of the name, so that two entries with one name stay apart.
    pub id: &'static str,
    pub run: &'static str,
    pub approved: &'static str,
}

pub const RUN_KEYS: &[RunKey] = &[
    RunKey {
        id: "startup:",
        run: r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
        approved: r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
    },
    RunKey {
        id: "startup-all:",
        run: r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run",
        approved: r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
    },
    RunKey {
        id: "startup-all32:",
        run: r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
        approved: r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32",
    },
];

/// Startup entries that are never offered: the Windows Security icon.
pub const KEEP_STARTUP: &[&str] = &["SecurityHealth"];

pub fn known_service(name: &str) -> bool {
    SERVICES.iter().any(|s| s.name.eq_ignore_ascii_case(name))
}

pub fn known_setting_value(key: &str, name: &str) -> bool {
    SETTINGS.iter().flat_map(|s| s.values).any(|v| v.key.eq_ignore_ascii_case(key) && v.name.eq_ignore_ascii_case(name))
}

pub fn known_startup_key(key: &str) -> bool {
    RUN_KEYS.iter().any(|r| r.approved.eq_ignore_ascii_case(key))
}

/// The name people see for something that was turned off.
pub fn title(id: &str) -> String {
    let service = SERVICES.iter().find(|s| s.name.eq_ignore_ascii_case(id)).map(|s| s.title);
    let setting = SETTINGS.iter().find(|s| s.id.eq_ignore_ascii_case(id)).map(|s| s.title);
    let swap = crate::swap::SWAPS.iter().find(|s| s.id.eq_ignore_ascii_case(id)).map(|s| s.title);
    service.or(setting).or(swap).or(startup_name(id)).unwrap_or(id).to_string()
}

pub fn startup_name(id: &str) -> Option<&str> {
    RUN_KEYS.iter().find_map(|r| id.strip_prefix(r.id))
}

/// Needs administrator rights, and is undone for the whole PC rather than for one user.
pub fn is_machine_key(key: &str) -> bool {
    !key.to_ascii_uppercase().starts_with("HKCU\\")
}
