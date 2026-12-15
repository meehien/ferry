# "Open in Ferry" in the Files (Nautilus) context menu.
# Installed to /usr/share/nautilus-python/extensions/; needs python-nautilus.
import subprocess

from gi.repository import GObject, Nautilus


class FerryMenu(GObject.GObject, Nautilus.MenuProvider):
    def _open(self, _item, uris):
        subprocess.Popen(["ferry", *uris])

    def _item(self, name, uris):
        item = Nautilus.MenuItem(name=name, label="Open in Ferry", icon="io.github.meehien.Ferry")
        item.connect("activate", self._open, uris)
        return item

    def get_file_items(self, files):
        uris = [f.get_uri() for f in files]
        return [self._item("Ferry::OpenSelection", uris)] if uris else []

    def get_background_items(self, folder):
        return [self._item("Ferry::OpenFolder", [folder.get_uri()])]
