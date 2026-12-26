//! What the interface is, for all versions: which actions, menus, options and tools there are and what they are called, where
//! things are, how large, and in which colours. A change here is a change of all versions, as they only draw it. How a window
//! is made of it, and what happens when something is pressed, is in shellship-ui.
//!
//! - `actions`: every action with its name, keys and menus; `shortcut`: the keys the user has chosen
//! - `options`: every option of the settings and of a connection, with its page; `tool`: windows for one task
//! - `toolbar`: the items of the toolbar; `tablook`: name, colour and pin of a tab
//! - `arrange`: where the parts of the window are; `layout`: the sizes of all windows
//! - `theme`: the colours; `icons`: the pictures of actions and places; `signs`: those for a connection
//! - `about`: the program itself

pub mod about;
pub mod actions;
pub mod arrange;
pub mod icons;
pub mod layout;
pub mod options;
pub mod shortcut;
pub mod signs;
pub mod tablook;
pub mod theme;
pub mod tool;
pub mod toolbar;
