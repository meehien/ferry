// What the desktop does for shellship-ui: the clipboard, files, programs, passwords and notices.
#pragma once

#include "bridge.h"

class AppService;

namespace desktop {

// These functions of the host. `service` shows the notices.
void give(bridge::Host &host, AppService *service);

} // namespace desktop
