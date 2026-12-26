//! Fixed words of the parts that a version draws by itself, as the button that closes a tab. All others come with the
//! values of [`draw`](crate::draw). A version has no words of its own (tests/architecture.rs).

macro_rules! words {
    ($($(#[$doc:meta])* $name:ident = $text:literal;)*) => {
        $($(#[$doc])* pub const $name: &str = $text;)*
        /// With their names, for the header of a version that is not in Rust.
        pub const ALL: &[(&str, &str)] = &[$((stringify!($name), $text)),*];
    };
}

words! {
    // ---- the window
    CLOSE_WINDOW = "Close ShellShip";
    MINIMIZE = "Minimize";
    MAXIMIZE = "Maximize";
    RESTORE = "Restore";
    MENU = "Menu";
    MORE_BUTTONS = "More Buttons";
    TRANSFERS = "Transfers";
    SAVED = "Saved Syncs and Searches";

    // ---- a pane
    NEW_TAB = "New Tab";
    FOLDERS_ABOVE = "Folders Above";
    EDIT_PATH = "Edit Path";
    PATH = "Path";
    TRY_AGAIN = "Try Again";
    FILTER_NAMES = "Filter names";

    // ---- a window inside the window
    CLOSE = "Close";
    CLOSE_WITH_KEY = "Close (Esc)";
    ABOUT_THIS = "About this";
    CLEAR = "Clear";
    BACK_TO_DEFAULT = "Back to the Default";
    LESS = "Less";
    MORE = "More";
    CHOOSE = "Choose…";
    /// Before the title of a row.
    CHOOSE_WHAT = "Choose ";
    CHOICES = "Choices";
    CHOOSE_COLOR = "Choose a Color";
    PRESS_KEYS = "Press the new keys";
    NO_KEYS = "No Keys";
    NONE = "None";

    // ---- the menu bar that macOS has for every program
    ABOUT = "About ShellShip";
    SETTINGS = "Settings…";
    HIDE = "Hide ShellShip";
    HIDE_OTHERS = "Hide Others";
    SHOW_ALL = "Show All";
    QUIT = "Quit ShellShip";
    WINDOW = "Window";
    ZOOM = "Zoom";
    FULL_SCREEN = "Enter Full Screen";

    // ---- the Qt version
    LOADING = "Loading…";
    FILTER_HINT = "Text in the name, or a pattern like *.log";
    SHOW_EVERYTHING = "Show everything again (Escape)";
    EDIT_FAVORITE = "Edit Favorite";
    REMOVE_FAVORITE = "Remove from Favorites";
    PIN = "Pin";
    UNPIN = "Unpin";
    RESET = "Reset to the default";
    CUSTOM_COLOR = "Custom…";
    NO_SHORTCUT = "No shortcut";
    PRESS_SHORTCUT = "Press shortcut";
    /// Of a connection in the list of all.
    CONNECTED = "Connected";
    PINNED = "Pinned to the menu";
    /// The device with the whole system
    FILE_SYSTEM = "File System";
    /// The kind of a file that the desktop does not know
    DOCUMENT = "Document";
    /// In a notice of the desktop
    SHOW_WINDOW = "Show ShellShip";
    /// Where passwords are kept, as in "Remember in the keyring".
    PASSWORD_STORE = "the keyring";
}
