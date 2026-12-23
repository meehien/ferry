// osascript -l JavaScript: a new window of a terminal that runs `program` in the place of the shell. Terminals that open a
// file type its name into a shell. It fails for a terminal it does not know, and when the user does not allow it.
ObjC.import('AppKit');

function run([name, program, file]) {
  if (name == 'default') {
    const app = $.NSWorkspace.sharedWorkspace.URLForApplicationToOpenURL($.NSURL.fileURLWithPath(program));
    name = ObjC.unwrap($.NSBundle.bundleWithURL(app).bundleIdentifier);
  }
  const ways = { 'com.apple.Terminal': terminal, 'com.googlecode.iterm2': iterm, 'com.mitchellh.ghostty': ghostty };
  ways[name](Application(name), program, file);
}

function iterm(app, program) {
  app.createWindowWithDefaultProfile({ command: program });
  app.activate();
}

function ghostty(app, program) {
  app.newWindow({ withConfiguration: { command: program } });
  app.activate();
}

// Only a file with settings can say it to Terminal. The window is to look like the others, and Terminal keeps the
// settings of each file that it opens as a profile, so that one is removed again.
function terminal(app, program, file) {
  const before = app.settingsSets.name();
  const theirs = $.NSUserDefaults.alloc.initWithSuiteName('com.apple.Terminal');
  const name = ObjC.unwrap(theirs.stringForKey('Default Window Settings')) || 'Basic';
  const all = theirs.dictionaryForKey('Window Settings');
  let look = all.isNil() ? all : all.objectForKey(name);
  if (look.isNil()) {
    look = $.NSDictionary.dictionaryWithContentsOfFile(`/System/Applications/Utilities/Terminal.app/Contents/Resources/Initial Settings/${name}.terminal`);
  }
  const settings = look.isNil() ? $.NSMutableDictionary.dictionary : $.NSMutableDictionary.dictionaryWithDictionary(look);
  settings.setObjectForKey('ShellShip', 'name');
  settings.setObjectForKey('Window Settings', 'type');
  settings.setObjectForKey(program, 'CommandString');
  settings.setObjectForKey(true, 'RunCommandAsShell');
  settings.writeToFileAtomically(file, true);
  app.open(Path(file));
  app.activate();
  app.settingsSets.name().filter(n => !before.includes(n)).forEach(n => app.settingsSets.byName(n).delete());
}
