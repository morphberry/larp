#include <cstdio>
#include <cstring>
#include <cwchar>

#include <reshade.hpp>

namespace {

using Present = reshade::addon_event_traits<reshade::addon_event::reshade_present>::decl;
Present present = nullptr;
HMODULE registered = nullptr;
const char *config = nullptr;
const char *message = nullptr;
int messages = 0;
#ifndef LARP_SMOKE_NO_HOST
int requests = 0;
uint32_t status = 0;
#endif

bool expect(bool ok, const char *label) {
    if (!ok) {
        std::fprintf(stderr, "FAIL %s\n", label);
    }
    return ok;
}

} // namespace

// The process provides ReShade's API to check registration and events without
// loading graphics code. It also provides the Larp control interface unless
// built to test refusal on an incompatible host.
extern "C" {

__declspec(dllexport) bool ReShadeRegisterAddon(HMODULE addon, uint32_t version) {
    if (version != RESHADE_API_VERSION || registered != nullptr) {
        return false;
    }
    registered = addon;
    return true;
}

__declspec(dllexport) void ReShadeUnregisterAddon(HMODULE addon) {
    if (addon == registered) {
        registered = nullptr;
    }
}

__declspec(dllexport) void ReShadeRegisterEvent(reshade::addon_event event, void *callback) {
    if (event == reshade::addon_event::reshade_present) {
        present = reinterpret_cast<Present>(callback);
    }
}

__declspec(dllexport) void ReShadeUnregisterEvent(reshade::addon_event event, void *callback) {
    if (event == reshade::addon_event::reshade_present && reinterpret_cast<Present>(callback) == present) {
        present = nullptr;
    }
}

__declspec(dllexport) void ReShadeLogMessage(HMODULE addon, int, const char *text) {
    if (addon == registered) {
        message = text;
        ++messages;
    }
}

__declspec(dllexport) bool ReShadeGetConfigValue(
    HMODULE addon, reshade::api::effect_runtime *runtime, const char *section, const char *key, char *value, size_t *size) {
    if (addon != registered || runtime != nullptr || config == nullptr
        || std::strcmp(section, "Larp.DLSSNR") != 0 || std::strcmp(key, "Enabled") != 0) {
        return false;
    }
    const size_t bytes = std::strlen(config) + 1;
    if (value == nullptr) {
        *size = bytes;
        return true;
    }
    if (*size < bytes) {
        return false;
    }
    std::memcpy(value, config, bytes);
    *size = bytes;
    return true;
}

#ifndef LARP_SMOKE_NO_HOST
__declspec(dllexport) uint32_t WINAPI LarpDlssNrControlV1(uint32_t operation) {
    if (operation != 0) {
        ++requests;
        status = operation == 1 ? 1 : 0;
    }
    return status;
}
#endif

} // extern "C"

int wmain(int argc, wchar_t **argv) {
    if (argc < 2) {
        return 2;
    }
    const bool disabled = argc > 2 && std::wcscmp(argv[2], L"off") == 0;
    const bool invalid = argc > 2 && std::wcscmp(argv[2], L"invalid") == 0;
    config = disabled ? "0" : invalid ? "1x" : nullptr;
    HMODULE module = LoadLibraryW(argv[1]);
    if (!expect(module != nullptr, "load_addon")) {
        return 1;
    }
    auto init = reinterpret_cast<bool (*)(HMODULE, HMODULE)>(GetProcAddress(module, "AddonInit"));
    auto uninit = reinterpret_cast<void (*)(HMODULE, HMODULE)>(GetProcAddress(module, "AddonUninit"));
    if (!expect(init && uninit, "entry_points")) {
        return 1;
    }

    const bool initialized = init(module, GetModuleHandleW(nullptr));
#ifdef LARP_SMOKE_NO_HOST
    if (!expect(!initialized && registered == nullptr && present == nullptr, "reject_missing_host")
        || !expect(messages == 1 && message && std::strstr(message, "no compatible host"), "missing_host_log")) {
        return 1;
    }
    std::puts("PASS reject_missing_host");
#else
    if (!expect(initialized && registered == module && present, "register_present")) {
        return 1;
    }
    present(nullptr);
    if (!expect(requests == (invalid ? 0 : 1), "startup_request")
        || !expect(message && std::strstr(message, (disabled || invalid) ? "off" : "Super Resolution"), "startup_status")) {
        return 1;
    }
    const int start_messages = messages;
    present(nullptr);
    if (!expect(messages == start_messages, "deduplicate_unchanged_status")) {
        return 1;
    }
    status = 3;
    present(nullptr);
    if (!expect(message && std::strstr(message, "could not record"), "refused_status")) {
        return 1;
    }
    status = 4;
    present(nullptr);
    if (!expect(message && std::strstr(message, "recorded NR output"), "recorded_status")) {
        return 1;
    }
    uninit(module, GetModuleHandleW(nullptr));
    if (!expect(registered == nullptr && present == nullptr, "unregister_present")) {
        return 1;
    }
    std::printf("PASS startup_%s_refused_recorded_and_unload\n", disabled ? "off" : invalid ? "invalid" : "default");
#endif
    FreeLibrary(module);
    return 0;
}
