#include <atomic>
#include <cstdint>
#include <mutex>

#include <reshade.hpp>

namespace {

// The host's versioned entry point owns all rendering and NGX calls.
enum class Operation : uint32_t { query, enable, disable };
enum class Status : uint32_t { off, needs_dlss, waiting, refused, recorded };
using Control = uint32_t(WINAPI *)(Operation);

Control control = nullptr;
std::once_flag startup;
std::atomic<uint32_t> previous_status{UINT32_MAX};

void apply_startup_config() {
    constexpr auto section = "Larp.DLSSNR";
    constexpr auto key = "Enabled";
    size_t size = 0;
    if (!reshade::get_config_value(nullptr, section, key, nullptr, &size)) {
        control(Operation::enable);
        return;
    }

    char value[2]{};
    if (size != sizeof(value) || !reshade::get_config_value(nullptr, section, key, value, &size)
        || value[1] != '\0' || (value[0] != '0' && value[0] != '1')) {
        reshade::log_message(reshade::log_level::warning,
            "Larp DLSS NR: [Larp.DLSSNR] Enabled must be 0 or 1. Using Larp's setting.");
        return;
    }
    control(value[0] == '1' ? Operation::enable : Operation::disable);
}

void on_present(reshade::api::effect_runtime *) {
    std::call_once(startup, apply_startup_config);
    const uint32_t status = control(Operation::query);
    if (previous_status.exchange(status, std::memory_order_relaxed) == status) {
        return;
    }

    using Level = reshade::log_level;
    switch (static_cast<Status>(status)) {
    case Status::off:
        reshade::log_message(Level::info, "Larp DLSS NR: off.");
        break;
    case Status::needs_dlss:
        reshade::log_message(Level::info, "Larp DLSS NR: waiting for DLSS Super Resolution.");
        break;
    case Status::waiting:
        reshade::log_message(Level::info, "Larp DLSS NR: waiting for NR output from the host.");
        break;
    case Status::refused:
        reshade::log_message(Level::warning, "Larp DLSS NR: host could not record NR output. See Larp's log for the failure.");
        break;
    case Status::recorded:
        reshade::log_message(Level::info, "Larp DLSS NR: host recorded NR output on its D3D12 command list.");
        break;
    default:
        reshade::log_message(Level::warning, "Larp DLSS NR: unrecognized host status.");
        break;
    }
}

} // namespace

extern "C" {

__declspec(dllexport) const char *NAME = "Larp DLSS Neural Rendering";
__declspec(dllexport) const char *DESCRIPTION = "Enables Larp's NGX neural-rendering pass and reports its status.";

__declspec(dllexport) bool AddonInit(HMODULE addon, HMODULE reshade_module) {
    if (!reshade::register_addon(addon, reshade_module)) {
        return false;
    }

    control = reinterpret_cast<Control>(GetProcAddress(GetModuleHandleW(nullptr), "LarpDlssNrControlV1"));
    if (control == nullptr) {
        reshade::log_message(reshade::log_level::warning, "Larp DLSS NR: this executable has no compatible host interface.");
        reshade::unregister_addon(addon, reshade_module);
        return false;
    }

    reshade::register_event<reshade::addon_event::reshade_present>(on_present);
    return true;
}

__declspec(dllexport) void AddonUninit(HMODULE addon, HMODULE reshade_module) {
    reshade::unregister_event<reshade::addon_event::reshade_present>(on_present);
    reshade::unregister_addon(addon, reshade_module);
}

} // extern "C"
