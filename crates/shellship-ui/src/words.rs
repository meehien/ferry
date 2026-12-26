//! Fixed words of the parts that a version draws by itself, as the button that closes a tab. All others come with the
//! values of [`draw`](crate::draw). A version has no words of its own (tests/architecture.rs).

macro_rules! words {
    ($($(#[$doc:meta])* $name:ident = $text:literal;)*) => {$($(#[$doc])* pub const $name: &str = $text;)*};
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
}
