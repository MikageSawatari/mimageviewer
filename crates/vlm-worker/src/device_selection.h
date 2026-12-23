#pragma once
#include <nlohmann/json.hpp>
#include <algorithm>
#include <cctype>
#include <stdexcept>
#include <string>

namespace worker_devices {
constexpr int kMesaDozenDriverId = 23;

inline bool is_dozen(const nlohmann::json & row) {
    return row.contains("driver_id") && row["driver_id"] == kMesaDozenDriverId;
}

// 自動選択は重複を拒否せず、Dozen以外が無ければ元の最大メモリ候補を保つ。
inline nlohmann::json luid_representative(const nlohmann::json & rows,
                                        const nlohmann::json & automatic_fallback = nullptr) {
    nlohmann::json candidates = nlohmann::json::array();
    for (const auto & row : rows) if (!is_dozen(row)) candidates.push_back(row);
    if (candidates.empty()) {
        if (!automatic_fallback.is_null()) return automatic_fallback;
        candidates = rows;
    }
    if (candidates.empty()) return nullptr;
    const auto & first = candidates.front();
    if (candidates.size() == 1 || !automatic_fallback.is_null()) return first;
    for (const auto & row : candidates) {
        if (!first.contains("pci_id") || !row.contains("pci_id") ||
            row["pci_id"] != first["pci_id"] || row["name"] != first["name"]) return nullptr;
    }
    return first;
}

inline std::string inventory_log_line(const nlohmann::json & row) {
    nlohmann::json details;
    for (const auto key : {"physical_index", "name", "driver_id", "driver_name", "luid", "pci_id"})
        details[key] = row.contains(key) ? row[key] : nlohmann::json(nullptr);
    return "vulkan_device " + details.dump(-1, ' ', true, nlohmann::json::error_handler_t::replace);
}

inline void map_inventory_devices(nlohmann::json & vulkan, const nlohmann::json & ggml) {
    for (auto & v : vulkan) {
        nlohmann::json matches = nlohmann::json::array();
        for (const auto & g : ggml) if (g["backend"] == "Vulkan" &&
            (v.contains("pci_id") ? g["device_id"] == v["pci_id"] : g["description"] == v["name"])) matches.push_back(g["name"]);
        size_t same_name = 0;
        nlohmann::json rows = nlohmann::json::array();
        for (const auto & other : vulkan) {
            if (other["name"] == v["name"]) ++same_name;
            if (v["luid"] != "" && other["luid"] == v["luid"]) rows.push_back(other);
        }
        const auto representative = luid_representative(rows);
        const bool can_represent = rows.empty() || (!representative.is_null() &&
            representative["physical_index"] == v["physical_index"]);
        v["ggml_name_candidates"] = matches;
        v["mapping"] = can_represent && matches.size() == 1 && (v.contains("pci_id") || same_name == 1)
            ? (v.contains("pci_id") ? "pci-id" : "unique-description") : "ambiguous/unavailable";
    }
}

// OS列挙とbackend初期化から分けた選択部分。LUIDを最新の一覧に直接照合する。
// 空LUIDでの既存VLM選択 (専用メモリ最大、0のみなら不採用) は変えない。
inline nlohmann::json select_inventory_device(const nlohmann::json & vulkan, const std::string & requested) {
    nlohmann::json selected;
    nlohmann::json candidates = nlohmann::json::array();
    size_t largest = 0;
    std::string normalized = requested;
    std::transform(normalized.begin(), normalized.end(), normalized.begin(), [](unsigned char c) { return char(std::toupper(c)); });
    for (const auto & v : vulkan) {
        if (!v.contains("dxgi") || v["dxgi"]["software"].get<bool>()) continue;
        auto bytes = v["dxgi"]["dedicated_bytes"].get<size_t>();
        if ((!normalized.empty() && v["luid"] == normalized) || (normalized.empty() && bytes > largest)) {
            selected = v;
            largest = bytes;
            if (!normalized.empty()) candidates.push_back(v);
        }
    }
    if (selected.is_null()) throw std::runtime_error("No matching DXGI/Vulkan adapter with valid LUID");
    if (normalized.empty()) {
        for (const auto & v : vulkan) if (v.contains("dxgi") && !v["dxgi"]["software"].get<bool>() &&
            v["luid"] == selected["luid"]) candidates.push_back(v);
    }
    selected = luid_representative(candidates, normalized.empty() ? selected : nlohmann::json(nullptr));
    if (selected.is_null()) throw std::runtime_error("Multiple Vulkan devices have the requested LUID");
    size_t same_name = 0;
    for (const auto & v : vulkan) if (v["name"] == selected["name"]) ++same_name;
    if (!selected.contains("pci_id") && same_name != 1)
        throw std::runtime_error("Cannot verify same-name GPUs without PCI identity; ggml exposes no LUID/UUID API");
    return selected;
}
}
