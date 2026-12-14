#include <jni.h>
#include <cstdint>
#include <cstring>
#include <vector>

#include "nexa_runtime_ffi.h"

namespace {
constexpr std::uint32_t kMaxRecords = 4096;
constexpr std::uint64_t kMaxPayloadBytes = 1024 * 1024;
constexpr std::size_t kRecordSize = 24;

std::uint32_t read_u32(const std::uint8_t *p) {
    return static_cast<std::uint32_t>(p[0]) |
           (static_cast<std::uint32_t>(p[1]) << 8) |
           (static_cast<std::uint32_t>(p[2]) << 16) |
           (static_cast<std::uint32_t>(p[3]) << 24);
}
std::uint64_t read_u64(const std::uint8_t *p) {
    std::uint64_t value = 0;
    for (unsigned i = 0; i != 8; ++i) value |= static_cast<std::uint64_t>(p[i]) << (8 * i);
    return value;
}
}

// Direct-buffer wire format: count 24-byte little-endian records followed by
// an optional payload area. Each record is node:u64, binding:u32, tag:u8,
// reserved[3], payload_offset:u32, payload_length:u32. Scalar bytes occupy the
// first bytes at payload_offset; UTF8/BYTES point into the same bounded area.
extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_portable_NexaRuntime_nativeApplyBatch(
    JNIEnv *env, jobject, jlong runtime_handle, jobject direct_batch,
    jint record_count, jlong program_generation) noexcept {
    try {
        if (runtime_handle == 0 || direct_batch == nullptr || record_count < 0 ||
            static_cast<std::uint32_t>(record_count) > kMaxRecords) return NEXA_FFI_INVALID_COUNT;
        auto *bytes = static_cast<const std::uint8_t *>(env->GetDirectBufferAddress(direct_batch));
        const jlong capacity = env->GetDirectBufferCapacity(direct_batch);
        if (env->ExceptionCheck()) { env->ExceptionClear(); return NEXA_FFI_INVALID_VALUE; }
        if (!bytes || capacity < 0) return NEXA_FFI_INVALID_COUNT;
        const auto count = static_cast<std::uint32_t>(record_count);
        const std::uint64_t records_bytes = static_cast<std::uint64_t>(count) * kRecordSize;
        if (records_bytes > static_cast<std::uint64_t>(capacity)) return NEXA_FFI_INVALID_COUNT;
        const auto payload_size = static_cast<std::uint64_t>(capacity) - records_bytes;
        if (payload_size > kMaxPayloadBytes) return NEXA_FFI_INVALID_COUNT;

        std::vector<NexaBindingUpdate> updates(count);
        std::vector<std::vector<std::uint8_t>> owned(count);
        std::uint64_t total_variable = 0;
        for (std::uint32_t i = 0; i < count; ++i) {
            const auto *r = bytes + static_cast<std::size_t>(i) * kRecordSize;
            auto &u = updates[i];
            u.node_id = read_u64(r); u.binding_id = read_u32(r + 8); u.value_tag = r[12];
            u.reserved[0] = r[13]; u.reserved[1] = r[14]; u.reserved[2] = r[15];
            const auto offset = read_u32(r + 16), length = read_u32(r + 20);
            if (offset > payload_size || length > payload_size - offset) return NEXA_FFI_INVALID_COUNT;
            const auto *p = bytes + records_bytes + offset;
            switch (u.value_tag) {
                case NEXA_VALUE_NULL: if (length) return NEXA_FFI_INVALID_VALUE; break;
                case NEXA_VALUE_BOOL: if (length != 1) return NEXA_FFI_INVALID_VALUE; u.value.boolean_value = p[0]; break;
                case NEXA_VALUE_I32: if (length != 4) return NEXA_FFI_INVALID_VALUE; std::memcpy(&u.value.i32_value, p, 4); break;
                case NEXA_VALUE_I64: if (length != 8) return NEXA_FFI_INVALID_VALUE; std::memcpy(&u.value.i64_value, p, 8); break;
                case NEXA_VALUE_F32: if (length != 4) return NEXA_FFI_INVALID_VALUE; std::memcpy(&u.value.f32_value, p, 4); break;
                case NEXA_VALUE_F64: if (length != 8) return NEXA_FFI_INVALID_VALUE; std::memcpy(&u.value.f64_value, p, 8); break;
                case NEXA_VALUE_UTF8: case NEXA_VALUE_BYTES:
                    total_variable += length;
                    if (total_variable > kMaxPayloadBytes) return NEXA_FFI_INVALID_COUNT;
                    owned[i].assign(p, p + length);
                    u.value.slice.data = owned[i].empty() ? nullptr : owned[i].data();
                    u.value.slice.length = length;
                    break;
                default: return NEXA_FFI_INVALID_VALUE;
            }
        }
        const auto status = nexa_runtime_apply_binding_updates_v1(
            reinterpret_cast<NexaRuntime *>(runtime_handle), updates.data(), count,
            static_cast<std::uint64_t>(program_generation));
        if (env->ExceptionCheck()) { env->ExceptionClear(); return NEXA_FFI_PANIC; }
        return status;
    } catch (...) {
        if (env->ExceptionCheck()) env->ExceptionClear();
        return NEXA_FFI_PANIC;
    }
}
