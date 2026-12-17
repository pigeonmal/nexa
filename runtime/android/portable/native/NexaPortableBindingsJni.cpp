#include <jni.h>

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <limits>
#include <new>
#include <utility>
#include <vector>

#include "nexa_runtime_ffi.h"

namespace {

constexpr std::uint32_t kMaxUpdateCount = 4096;
constexpr std::uint32_t kMaxProgramBytes = 64 * 1024 * 1024;
constexpr std::uint32_t kMaxDeltaBytes = 32 * 1024 * 1024;
constexpr std::size_t kMaxVariableBytes = 1024 * 1024;
constexpr std::size_t kProgramInfoWireBytes = 32;
constexpr std::size_t kProgramSnapshotInfoWireBytes = 24;
constexpr std::size_t kSnapshotLengthsWireBytes = 8;
constexpr std::size_t kInvokeResultWireBytes = 16;
constexpr std::size_t kWireRecordBytes = 24;
constexpr std::size_t kWireHeaderBytes = 16;
constexpr std::size_t kAsyncValueHeaderBytes = 8;
constexpr std::size_t kAsyncTaskOwnerBytes = 24;
constexpr std::size_t kAsyncTaskTokenBytes = 24;
constexpr std::size_t kAsyncEffectTokenBytes = 32;
constexpr std::size_t kAsyncEffectHeaderBytes = 64;
constexpr std::size_t kCapabilityGrantFixedBytes = 20;
constexpr std::size_t kMaxAsyncValueCount = 256;
constexpr std::size_t kMaxAsyncPayloadBytes = 1024 * 1024;
constexpr std::size_t kMaxCapabilityStableIdBytes = 128;
constexpr std::size_t kMaxCapabilityGrantBytes =
    kCapabilityGrantFixedBytes + kMaxCapabilityStableIdBytes + kMaxAsyncValueCount;
constexpr std::uint32_t kMaxAsyncEffectBytes =
    static_cast<std::uint32_t>(kAsyncEffectHeaderBytes + kMaxAsyncPayloadBytes);
constexpr std::uint8_t kTagNull = 0;
constexpr std::uint8_t kTagBool = 1;
constexpr std::uint8_t kTagI32 = 2;
constexpr std::uint8_t kTagI64 = 3;
constexpr std::uint8_t kTagF32 = 4;
constexpr std::uint8_t kTagF64 = 5;
constexpr std::uint8_t kTagUtf8 = 6;
constexpr std::uint8_t kTagBytes = 7;

static_assert(sizeof(NexaRuntimeProgramInfo) == kProgramInfoWireBytes);
static_assert(sizeof(NexaRuntimeSnapshotInfo) == kProgramSnapshotInfoWireBytes);
static_assert(sizeof(NexaCapabilityGrantV1) == 48);
static_assert(sizeof(NexaTaskOwnerV1) == kAsyncTaskOwnerBytes);
static_assert(sizeof(NexaTaskTokenV1) == kAsyncTaskTokenBytes);
static_assert(sizeof(NexaEffectTokenV1) == kAsyncEffectTokenBytes);
static_assert(sizeof(std::uintptr_t) <= sizeof(std::uint64_t));

jint status(NexaFfiStatus value) noexcept {
    return static_cast<jint>(value);
}

void clear_pending_exception(JNIEnv *env) noexcept {
    if (env != nullptr && env->ExceptionCheck()) {
        env->ExceptionClear();
    }
}

std::uint32_t read_u32_le(const std::uint8_t *bytes) noexcept {
    return static_cast<std::uint32_t>(bytes[0]) |
        (static_cast<std::uint32_t>(bytes[1]) << 8) |
        (static_cast<std::uint32_t>(bytes[2]) << 16) |
        (static_cast<std::uint32_t>(bytes[3]) << 24);
}

std::uint64_t read_u64_le(const std::uint8_t *bytes) noexcept {
    std::uint64_t result = 0;
    for (std::size_t index = 0; index < 8; ++index) {
        result |= static_cast<std::uint64_t>(bytes[index]) << (index * 8);
    }
    return result;
}

void write_u32_le(std::uint8_t *bytes, std::uint32_t value) noexcept {
    for (std::size_t index = 0; index < 4; ++index) {
        bytes[index] = static_cast<std::uint8_t>(value >> (index * 8));
    }
}

void write_u64_le(std::uint8_t *bytes, std::uint64_t value) noexcept {
    for (std::size_t index = 0; index < 8; ++index) {
        bytes[index] = static_cast<std::uint8_t>(value >> (index * 8));
    }
}

bool direct_buffer(
    JNIEnv *env,
    jobject buffer,
    std::uint8_t **address,
    std::size_t *capacity) noexcept {
    if (env == nullptr || buffer == nullptr || address == nullptr || capacity == nullptr) return false;
    const jlong direct_capacity = env->GetDirectBufferCapacity(buffer);
    if (env->ExceptionCheck()) {
        clear_pending_exception(env);
        return false;
    }
    if (direct_capacity < 0) return false;
    auto *data = static_cast<std::uint8_t *>(env->GetDirectBufferAddress(buffer));
    if (env->ExceptionCheck()) {
        clear_pending_exception(env);
        return false;
    }
    if (direct_capacity > 0 && data == nullptr) return false;
    *address = data;
    *capacity = static_cast<std::size_t>(direct_capacity);
    return true;
}

bool ranges_overlap(
    const std::uint8_t *left,
    std::size_t left_size,
    const std::uint8_t *right,
    std::size_t right_size) noexcept {
    if (left_size == 0 || right_size == 0 || left == nullptr || right == nullptr) return false;
    const auto left_start = reinterpret_cast<std::uintptr_t>(left);
    const auto right_start = reinterpret_cast<std::uintptr_t>(right);
    if (left_size > std::numeric_limits<std::uintptr_t>::max() - left_start ||
        right_size > std::numeric_limits<std::uintptr_t>::max() - right_start) {
        return true;
    }
    const auto left_end = left_start + left_size;
    const auto right_end = right_start + right_size;
    return left_start < right_end && right_start < left_end;
}

bool zero_bytes(const std::uint8_t *bytes, std::size_t length) noexcept {
    for (std::size_t index = 0; index < length; ++index) {
        if (bytes[index] != 0) return false;
    }
    return true;
}

bool valid_utf8(const std::uint8_t *bytes, std::size_t length) noexcept {
    if (length > 0 && bytes == nullptr) return false;
    std::size_t offset = 0;
    while (offset < length) {
        const std::uint8_t first = bytes[offset];
        if (first <= 0x7f) {
            ++offset;
            continue;
        }
        if (first >= 0xc2 && first <= 0xdf) {
            if (length - offset < 2 || (bytes[offset + 1] & 0xc0) != 0x80) return false;
            offset += 2;
            continue;
        }
        if (first >= 0xe0 && first <= 0xef) {
            if (length - offset < 3) return false;
            const std::uint8_t second = bytes[offset + 1];
            const std::uint8_t third = bytes[offset + 2];
            if ((third & 0xc0) != 0x80) return false;
            if (first == 0xe0) {
                if (second < 0xa0 || second > 0xbf) return false;
            } else if (first == 0xed) {
                if (second < 0x80 || second > 0x9f) return false;
            } else if ((second & 0xc0) != 0x80) {
                return false;
            }
            offset += 3;
            continue;
        }
        if (first >= 0xf0 && first <= 0xf4) {
            if (length - offset < 4) return false;
            const std::uint8_t second = bytes[offset + 1];
            if ((bytes[offset + 2] & 0xc0) != 0x80 || (bytes[offset + 3] & 0xc0) != 0x80) {
                return false;
            }
            if (first == 0xf0) {
                if (second < 0x90 || second > 0xbf) return false;
            } else if (first == 0xf4) {
                if (second < 0x80 || second > 0x8f) return false;
            } else if ((second & 0xc0) != 0x80) {
                return false;
            }
            offset += 4;
            continue;
        }
        return false;
    }
    return true;
}

bool valid_stable_capability_id(const std::uint8_t *bytes, std::size_t length) noexcept {
    if (bytes == nullptr || length == 0 || length > kMaxCapabilityStableIdBytes) return false;
    for (std::size_t index = 0; index < length; ++index) {
        const std::uint8_t value = bytes[index];
        if (!((value >= 'a' && value <= 'z') || (value >= '0' && value <= '9') ||
              value == '.' || value == '-' || value == '_' || value == ':')) {
            return false;
        }
    }
    return true;
}

bool valid_async_value_tag(std::uint8_t tag) noexcept {
    return tag == kTagBool || tag == kTagI32 || tag == kTagI64 || tag == kTagF64 ||
        tag == kTagUtf8 || tag == kTagBytes;
}

struct OwnedAsyncValue {
    NexaValueV1 record{};
    std::vector<std::uint8_t> bytes;
};

bool decode_async_values(
    const std::uint8_t *input,
    std::size_t capacity,
    std::uint32_t value_count,
    std::vector<OwnedAsyncValue> *owned_values,
    std::vector<NexaValueV1> *records) {
    if (owned_values == nullptr || records == nullptr || value_count > kMaxAsyncValueCount ||
        capacity > kMaxAsyncPayloadBytes || (capacity > 0 && input == nullptr)) {
        return false;
    }
    owned_values->clear();
    records->clear();
    owned_values->reserve(value_count);
    std::size_t offset = 0;
    for (std::uint32_t index = 0; index < value_count; ++index) {
        if (offset > capacity || capacity - offset < kAsyncValueHeaderBytes) return false;
        const std::uint8_t tag = input[offset];
        if (!zero_bytes(input + offset + 1, 3)) return false;
        const std::uint32_t payload_length = read_u32_le(input + offset + 4);
        offset += kAsyncValueHeaderBytes;
        if (payload_length > kMaxAsyncPayloadBytes || payload_length > capacity - offset) return false;
        const std::uint8_t *payload = payload_length == 0 ? nullptr : input + offset;

        OwnedAsyncValue decoded{};
        decoded.record.value_tag = tag;
        switch (tag) {
            case kTagBool:
                if (payload_length != 1 || payload[0] > 1) return false;
                decoded.record.value.boolean_value = payload[0];
                break;
            case kTagI32: {
                if (payload_length != sizeof(std::uint32_t)) return false;
                const std::uint32_t bits = read_u32_le(payload);
                std::memcpy(&decoded.record.value.i32_value, &bits, sizeof(bits));
                break;
            }
            case kTagI64: {
                if (payload_length != sizeof(std::uint64_t)) return false;
                const std::uint64_t bits = read_u64_le(payload);
                std::memcpy(&decoded.record.value.i64_value, &bits, sizeof(bits));
                break;
            }
            case kTagF64: {
                if (payload_length != sizeof(std::uint64_t)) return false;
                const std::uint64_t bits = read_u64_le(payload);
                std::memcpy(&decoded.record.value.f64_value, &bits, sizeof(bits));
                break;
            }
            case kTagUtf8:
                if (!valid_utf8(payload, payload_length)) return false;
                [[fallthrough]];
            case kTagBytes:
                if (payload_length > 0) {
                    decoded.bytes.assign(payload, payload + payload_length);
                }
                break;
            default:
                // ABI 3 effect values reject NULL, F32, and unknown tags.
                return false;
        }
        offset += payload_length;
        owned_values->push_back(std::move(decoded));
    }
    if (offset != capacity) return false;

    records->reserve(owned_values->size());
    for (OwnedAsyncValue &decoded : *owned_values) {
        switch (decoded.record.value_tag) {
            case kTagUtf8:
            case kTagBytes:
                decoded.record.value.slice.data = decoded.bytes.empty() ? nullptr : decoded.bytes.data();
                decoded.record.value.slice.length = static_cast<std::uint32_t>(decoded.bytes.size());
                break;
            default:
                break;
        }
        records->push_back(decoded.record);
    }
    return true;
}

NexaTaskOwnerV1 decode_task_owner(const std::uint8_t *bytes) noexcept {
    return NexaTaskOwnerV1{
        read_u64_le(bytes),
        read_u64_le(bytes + 8),
        read_u64_le(bytes + 16),
    };
}

NexaTaskTokenV1 decode_task_token(const std::uint8_t *bytes) noexcept {
    return NexaTaskTokenV1{
        read_u64_le(bytes),
        read_u64_le(bytes + 8),
        read_u64_le(bytes + 16),
    };
}

NexaEffectTokenV1 decode_effect_token(const std::uint8_t *bytes) noexcept {
    return NexaEffectTokenV1{
        read_u64_le(bytes),
        read_u64_le(bytes + 8),
        read_u64_le(bytes + 16),
        read_u64_le(bytes + 24),
    };
}

void encode_task_token(std::uint8_t *bytes, const NexaTaskTokenV1 &token) noexcept {
    write_u64_le(bytes, token.runtime_instance);
    write_u64_le(bytes + 8, token.generation);
    write_u64_le(bytes + 16, token.task_id);
}

bool read_wire_update(
    const std::uint8_t *buffer,
    std::size_t capacity,
    std::size_t records_bytes,
    std::size_t record_offset,
    std::size_t *variable_bytes,
    NexaBindingUpdate *output) noexcept {
    if (buffer == nullptr || output == nullptr || variable_bytes == nullptr ||
        record_offset > records_bytes || records_bytes - record_offset < kWireRecordBytes) {
        return false;
    }

    const std::uint8_t *record = buffer + record_offset;
    const std::uint8_t tag = record[12];
    if (!zero_bytes(record + 13, 3)) return false;

    NexaBindingUpdate update{};
    update.node_id = read_u64_le(record);
    update.binding_id = read_u32_le(record + 8);
    update.value_tag = tag;

    const std::uint8_t *payload = record + kWireHeaderBytes;
    switch (tag) {
        case kTagNull:
            if (!zero_bytes(payload, 8)) return false;
            break;
        case kTagBool:
            if (payload[0] > 1 || !zero_bytes(payload + 1, 7)) return false;
            update.value.boolean_value = payload[0];
            break;
        case kTagI32: {
            if (!zero_bytes(payload + 4, 4)) return false;
            const std::uint32_t bits = read_u32_le(payload);
            std::memcpy(&update.value.i32_value, &bits, sizeof(bits));
            break;
        }
        case kTagI64: {
            const std::uint64_t bits = read_u64_le(payload);
            std::memcpy(&update.value.i64_value, &bits, sizeof(bits));
            break;
        }
        case kTagF32: {
            if (!zero_bytes(payload + 4, 4)) return false;
            const std::uint32_t bits = read_u32_le(payload);
            std::memcpy(&update.value.f32_value, &bits, sizeof(bits));
            break;
        }
        case kTagF64: {
            const std::uint64_t bits = read_u64_le(payload);
            std::memcpy(&update.value.f64_value, &bits, sizeof(bits));
            break;
        }
        case kTagUtf8:
        case kTagBytes: {
            const std::uint32_t offset = read_u32_le(payload);
            const std::uint32_t length = read_u32_le(payload + 4);
            const std::size_t data_offset = static_cast<std::size_t>(offset);
            const std::size_t data_length = static_cast<std::size_t>(length);
            if (data_length > 0 && data_offset < records_bytes) return false;
            if (data_offset > capacity || data_length > capacity - data_offset) return false;
            if (data_length > kMaxVariableBytes - *variable_bytes) return false;
            *variable_bytes += data_length;
            update.value.slice.data = data_length == 0 ? nullptr : buffer + data_offset;
            update.value.slice.length = length;
            break;
        }
        default:
            return false;
    }

    *output = update;
    return true;
}

}  // namespace

extern "C" JNIEXPORT jlong JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeCreateRuntime(
    JNIEnv *env,
    jclass,
    jlong initial_generation) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return 0;
    }
    if (initial_generation < 0) return 0;

    try {
        NexaRuntime *runtime = nexa_runtime_create_v1(
            static_cast<std::uint64_t>(initial_generation));
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            if (runtime != nullptr) nexa_runtime_destroy_v1(runtime);
            return 0;
        }
        return static_cast<jlong>(reinterpret_cast<std::uintptr_t>(runtime));
    } catch (...) {
        clear_pending_exception(env);
        return 0;
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeDefineCapability(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject encoded_grant) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0) return status(NEXA_FFI_INVALID_VALUE);

    std::uint8_t *bytes = nullptr;
    std::size_t capacity = 0;
    if (!direct_buffer(env, encoded_grant, &bytes, &capacity) || bytes == nullptr ||
        capacity < kCapabilityGrantFixedBytes + 1 || capacity > kMaxCapabilityGrantBytes) {
        return status(NEXA_FFI_INVALID_VALUE);
    }

    try {
        std::size_t offset = 0;
        const std::uint32_t capability_id = read_u32_le(bytes + offset);
        offset += sizeof(std::uint32_t);
        const std::uint32_t stable_length = read_u32_le(bytes + offset);
        offset += sizeof(std::uint32_t);
        if (stable_length == 0 || stable_length > kMaxCapabilityStableIdBytes ||
            stable_length > capacity - offset) {
            return status(NEXA_FFI_INVALID_VALUE);
        }
        const std::uint8_t *stable_id = bytes + offset;
        if (!valid_stable_capability_id(stable_id, stable_length)) {
            return status(NEXA_FFI_INVALID_VALUE);
        }
        offset += stable_length;
        if (capacity - offset < 8) return status(NEXA_FFI_INVALID_VALUE);
        const std::uint32_t abi_version = read_u32_le(bytes + offset);
        offset += sizeof(std::uint32_t);
        const std::uint32_t argument_count = read_u32_le(bytes + offset);
        offset += sizeof(std::uint32_t);
        if (abi_version == 0 || argument_count > kMaxAsyncValueCount ||
            argument_count > capacity - offset || capacity - offset - argument_count != 4) {
            return status(NEXA_FFI_INVALID_VALUE);
        }
        const std::uint8_t *argument_tags = argument_count == 0 ? nullptr : bytes + offset;
        for (std::uint32_t index = 0; index < argument_count; ++index) {
            if (!valid_async_value_tag(argument_tags[index])) {
                return status(NEXA_FFI_INVALID_VALUE);
            }
        }
        offset += argument_count;
        const std::uint8_t result_tag = bytes[offset++];
        const std::uint8_t effect_flags = bytes[offset++];
        if ((result_tag != kTagNull && !valid_async_value_tag(result_tag)) ||
            (effect_flags & 0xfc) != 0 || !zero_bytes(bytes + offset, 2)) {
            return status(NEXA_FFI_INVALID_VALUE);
        }

        NexaCapabilityGrantV1 grant{};
        grant.capability_id = capability_id;
        grant.stable_id.data = stable_id;
        grant.stable_id.length = stable_length;
        grant.abi_version = abi_version;
        grant.argument_tags = argument_tags;
        grant.argument_count = argument_count;
        grant.result_tag = result_tag;
        grant.effect_flags = effect_flags;
        grant.reserved[0] = 0;
        grant.reserved[1] = 0;
        const auto ffi_status = nexa_runtime_define_capability_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            &grant);
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeLoadProgramAtRevision(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject encoded_program,
    jlong program_generation,
    jlong program_revision) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0 || program_generation < 0) return status(NEXA_FFI_INVALID_VALUE);
    std::uint8_t *program = nullptr;
    std::size_t length = 0;
    if (!direct_buffer(env, encoded_program, &program, &length) || length == 0 ||
        length > kMaxProgramBytes || length > std::numeric_limits<std::uint32_t>::max()) {
        return status(NEXA_FFI_INVALID_COUNT);
    }
    try {
        const auto ffi_status = nexa_runtime_load_program_at_revision_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            program,
            static_cast<std::uint32_t>(length),
            static_cast<std::uint64_t>(program_generation),
            static_cast<std::uint64_t>(program_revision));
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeSeedStateSnapshot(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject encoded_snapshot,
    jlong expected_generation,
    jlong expected_state_revision) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0 || expected_generation < 0 || expected_state_revision < 0) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    std::uint8_t *snapshot = nullptr;
    std::size_t length = 0;
    if (!direct_buffer(env, encoded_snapshot, &snapshot, &length) || length == 0 ||
        length > 16 * 1024 * 1024 || length > std::numeric_limits<std::uint32_t>::max()) {
        return status(NEXA_FFI_INVALID_COUNT);
    }
    try {
        const auto ffi_status = nexa_runtime_seed_state_snapshot_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            snapshot,
            static_cast<std::uint32_t>(length),
            static_cast<std::uint64_t>(expected_generation),
            static_cast<std::uint64_t>(expected_state_revision));
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeApplyProgramDelta(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject encoded_delta,
    jlong program_generation) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0 || program_generation < 0) return status(NEXA_FFI_INVALID_VALUE);
    std::uint8_t *delta = nullptr;
    std::size_t length = 0;
    if (!direct_buffer(env, encoded_delta, &delta, &length) || length == 0 ||
        length > kMaxDeltaBytes || length > std::numeric_limits<std::uint32_t>::max()) {
        return status(NEXA_FFI_INVALID_COUNT);
    }
    try {
        const auto ffi_status = nexa_runtime_apply_program_delta_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            delta,
            static_cast<std::uint32_t>(length),
            static_cast<std::uint64_t>(program_generation));
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeProgramInfo(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject output_info) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0) return status(NEXA_FFI_INVALID_VALUE);
    std::uint8_t *output = nullptr;
    std::size_t capacity = 0;
    if (!direct_buffer(env, output_info, &output, &capacity) ||
        capacity != kProgramInfoWireBytes ||
        reinterpret_cast<std::uintptr_t>(output) % alignof(std::uint64_t) != 0) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    try {
        NexaRuntimeProgramInfo info{};
        const auto ffi_status = nexa_runtime_program_info_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)), &info);
        if (ffi_status != NEXA_FFI_OK) return status(ffi_status);
        write_u64_le(output, info.generation);
        write_u32_le(output + 8, info.app_identity_length);
        write_u32_le(output + 12, info.template_count);
        write_u32_le(output + 16, info.node_count);
        write_u32_le(output + 20, info.function_count);
        write_u32_le(output + 24, info.state_slot_count);
        write_u32_le(output + 28, info.capability_count);
        return status(NEXA_FFI_OK);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeProgramSnapshotInfo(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject output_info) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0) return status(NEXA_FFI_INVALID_VALUE);
    std::uint8_t *output = nullptr;
    std::size_t capacity = 0;
    if (!direct_buffer(env, output_info, &output, &capacity) ||
        capacity != kProgramSnapshotInfoWireBytes || output == nullptr ||
        reinterpret_cast<std::uintptr_t>(output) % alignof(std::uint64_t) != 0) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    try {
        NexaRuntimeSnapshotInfo info{};
        const auto ffi_status = nexa_runtime_program_snapshot_info_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)), &info);
        if (ffi_status != NEXA_FFI_OK) return status(ffi_status);
        write_u64_le(output, info.generation);
        write_u64_le(output + 8, info.state_revision);
        write_u32_le(output + 16, info.program_length);
        write_u32_le(output + 20, info.state_length);
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(NEXA_FFI_OK);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeCopyProgramSnapshot(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jlong expected_generation,
    jlong expected_state_revision,
    jobject program_output,
    jobject required_lengths,
    jobject state_output) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0 || expected_generation < 0 || expected_state_revision < 0) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    std::uint8_t *program = nullptr;
    std::uint8_t *lengths = nullptr;
    std::uint8_t *state = nullptr;
    std::size_t program_capacity = 0;
    std::size_t lengths_capacity = 0;
    std::size_t state_capacity = 0;
    if (!direct_buffer(env, program_output, &program, &program_capacity) ||
        !direct_buffer(env, required_lengths, &lengths, &lengths_capacity) ||
        !direct_buffer(env, state_output, &state, &state_capacity) ||
        program_capacity == 0 || program_capacity > kMaxProgramBytes || program == nullptr ||
        state_capacity < 40 || state_capacity > 16 * 1024 * 1024 || state == nullptr ||
        lengths_capacity != kSnapshotLengthsWireBytes || lengths == nullptr ||
        reinterpret_cast<std::uintptr_t>(lengths) % alignof(std::uint32_t) != 0 ||
        program_capacity > std::numeric_limits<std::uint32_t>::max() ||
        state_capacity > std::numeric_limits<std::uint32_t>::max() ||
        ranges_overlap(program, program_capacity, lengths, lengths_capacity) ||
        ranges_overlap(program, program_capacity, state, state_capacity) ||
        ranges_overlap(state, state_capacity, lengths, lengths_capacity)) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    write_u32_le(lengths, 0);
    write_u32_le(lengths + 4, 0);
    try {
        std::uint32_t required_program_length = 0;
        std::uint32_t required_state_length = 0;
        const auto ffi_status = nexa_runtime_copy_program_snapshot_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            static_cast<std::uint64_t>(expected_generation),
            static_cast<std::uint64_t>(expected_state_revision),
            program,
            static_cast<std::uint32_t>(program_capacity),
            &required_program_length,
            state,
            static_cast<std::uint32_t>(state_capacity),
            &required_state_length);
        write_u32_le(lengths, required_program_length);
        write_u32_le(lengths + 4, required_state_length);
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeForkProgramDelta(
    JNIEnv *env,
    jclass,
    jlong active_handle,
    jobject encoded_delta,
    jlong expected_generation,
    jobject output_candidate) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (active_handle == 0 || expected_generation < 0) return status(NEXA_FFI_INVALID_VALUE);
    std::uint8_t *delta = nullptr;
    std::size_t delta_length = 0;
    std::uint8_t *candidate_bytes = nullptr;
    std::size_t candidate_capacity = 0;
    if (!direct_buffer(env, encoded_delta, &delta, &delta_length) || delta == nullptr ||
        delta_length == 0 || delta_length > kMaxDeltaBytes ||
        delta_length > std::numeric_limits<std::uint32_t>::max() ||
        !direct_buffer(env, output_candidate, &candidate_bytes, &candidate_capacity) ||
        candidate_capacity != sizeof(std::uint64_t) || candidate_bytes == nullptr ||
        reinterpret_cast<std::uintptr_t>(candidate_bytes) % alignof(std::uint64_t) != 0) {
        return status(NEXA_FFI_INVALID_COUNT);
    }
    write_u64_le(candidate_bytes, 0);
    try {
        NexaRuntime *candidate = nullptr;
        const auto ffi_status = nexa_runtime_fork_program_delta_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(active_handle)),
            delta,
            static_cast<std::uint32_t>(delta_length),
            static_cast<std::uint64_t>(expected_generation),
            &candidate);
        if (ffi_status == NEXA_FFI_OK) {
            if (candidate == nullptr) return status(NEXA_FFI_PANIC);
            const auto candidate_address = reinterpret_cast<std::uintptr_t>(candidate);
            write_u64_le(candidate_bytes, static_cast<std::uint64_t>(candidate_address));
        }
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            if (candidate != nullptr) nexa_runtime_destroy_v1(candidate);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT void JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeDestroyRuntime(
    JNIEnv *env,
    jclass,
    jlong runtime_handle) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return;
    }
    if (runtime_handle == 0) return;
    try {
        nexa_runtime_destroy_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)));
        if (env->ExceptionCheck()) clear_pending_exception(env);
    } catch (...) {
        clear_pending_exception(env);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeProgramRevision(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject output_revision) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0) return status(NEXA_FFI_INVALID_VALUE);
    std::uint8_t *output = nullptr;
    std::size_t capacity = 0;
    if (!direct_buffer(env, output_revision, &output, &capacity) || capacity != sizeof(std::uint64_t)) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    try {
        std::uint64_t revision = 0;
        const auto ffi_status = nexa_runtime_program_revision_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)), &revision);
        if (ffi_status != NEXA_FFI_OK) return status(ffi_status);
        write_u64_le(output, revision);
        return status(NEXA_FFI_OK);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeCopyAppIdentity(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject output_identity) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0) return status(NEXA_FFI_INVALID_VALUE);
    std::uint8_t *output = nullptr;
    std::size_t capacity = 0;
    if (!direct_buffer(env, output_identity, &output, &capacity) ||
        capacity > std::numeric_limits<std::uint32_t>::max()) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    try {
        std::uint32_t required_length = 0;
        const auto ffi_status = nexa_runtime_copy_app_identity_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            output,
            static_cast<std::uint32_t>(capacity),
            &required_length);
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeInvoke(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jlong function_id,
    jobject output_result,
    jobject output_bytes) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0 || function_id < 0 ||
        static_cast<std::uint64_t>(function_id) > std::numeric_limits<std::uint32_t>::max()) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    std::uint8_t *result_bytes = nullptr;
    std::size_t result_capacity = 0;
    std::uint8_t *output = nullptr;
    std::size_t output_capacity = 0;
    if (!direct_buffer(env, output_result, &result_bytes, &result_capacity) ||
        result_capacity != kInvokeResultWireBytes ||
        !direct_buffer(env, output_bytes, &output, &output_capacity) ||
        output_capacity > std::numeric_limits<std::uint32_t>::max()) {
        return status(NEXA_FFI_INVALID_VALUE);
    }

    try {
        NexaVmResult value{};
        std::uint32_t required_length = 0;
        const auto ffi_status = nexa_runtime_invoke_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            static_cast<std::uint32_t>(function_id),
            &value,
            output,
            static_cast<std::uint32_t>(output_capacity),
            &required_length);
        if (ffi_status == NEXA_FFI_OK || ffi_status == NEXA_FFI_BUFFER_TOO_SMALL) {
            result_bytes[0] = ffi_status == NEXA_FFI_OK ? value.value_tag : kTagNull;
            result_bytes[1] = 0;
            result_bytes[2] = 0;
            result_bytes[3] = 0;
            std::uint64_t payload = 0;
            if (ffi_status == NEXA_FFI_OK) {
                switch (value.value_tag) {
                    case kTagBool: payload = value.value.boolean_value; break;
                    case kTagI32: payload = static_cast<std::uint64_t>(
                        static_cast<std::int64_t>(value.value.i32_value)); break;
                    case kTagI64: payload = static_cast<std::uint64_t>(value.value.i64_value); break;
                    case kTagF32: {
                        std::uint32_t bits = 0;
                        std::memcpy(&bits, &value.value.f32_value, sizeof(bits));
                        payload = bits;
                        break;
                    }
                    case kTagF64: std::memcpy(&payload, &value.value.f64_value, sizeof(payload)); break;
                    default: break;
                }
            }
            write_u64_le(result_bytes + 4, payload);
            write_u32_le(result_bytes + 12, required_length);
        }
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeInvokeArgs(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jlong function_id,
    jobject encoded_arguments,
    jint argument_count,
    jobject output_result,
    jobject output_bytes) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0 || function_id < 0 ||
        static_cast<std::uint64_t>(function_id) > std::numeric_limits<std::uint32_t>::max() ||
        argument_count < 0 || static_cast<std::size_t>(argument_count) > kMaxAsyncValueCount) {
        return status(NEXA_FFI_INVALID_COUNT);
    }
    std::uint8_t *arguments = nullptr;
    std::uint8_t *result_bytes = nullptr;
    std::uint8_t *output = nullptr;
    std::size_t argument_capacity = 0;
    std::size_t result_capacity = 0;
    std::size_t output_capacity = 0;
    if (!direct_buffer(env, encoded_arguments, &arguments, &argument_capacity) ||
        !direct_buffer(env, output_result, &result_bytes, &result_capacity) ||
        result_capacity != kInvokeResultWireBytes ||
        !direct_buffer(env, output_bytes, &output, &output_capacity) ||
        output_capacity > std::numeric_limits<std::uint32_t>::max() ||
        argument_capacity > kMaxAsyncPayloadBytes ||
        (argument_capacity > 0 && arguments == nullptr)) {
        return status(NEXA_FFI_INVALID_VALUE);
    }

    try {
        std::vector<OwnedAsyncValue> owned_values;
        std::vector<NexaValueV1> records;
        if (!decode_async_values(
                arguments,
                argument_capacity,
                static_cast<std::uint32_t>(argument_count),
                &owned_values,
                &records)) {
            return status(NEXA_FFI_INVALID_VALUE);
        }
        NexaVmResult value{};
        std::uint32_t required_length = 0;
        const auto ffi_status = nexa_runtime_invoke_args_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            static_cast<std::uint32_t>(function_id),
            records.empty() ? nullptr : records.data(),
            static_cast<std::uint32_t>(records.size()),
            &value,
            output,
            static_cast<std::uint32_t>(output_capacity),
            &required_length);
        if (ffi_status == NEXA_FFI_OK || ffi_status == NEXA_FFI_BUFFER_TOO_SMALL) {
            result_bytes[0] = ffi_status == NEXA_FFI_OK ? value.value_tag : kTagNull;
            result_bytes[1] = 0;
            result_bytes[2] = 0;
            result_bytes[3] = 0;
            std::uint64_t payload = 0;
            if (ffi_status == NEXA_FFI_OK) {
                switch (value.value_tag) {
                    case kTagBool: payload = value.value.boolean_value; break;
                    case kTagI32: payload = static_cast<std::uint64_t>(
                        static_cast<std::int64_t>(value.value.i32_value)); break;
                    case kTagI64: payload = static_cast<std::uint64_t>(value.value.i64_value); break;
                    case kTagF32: {
                        std::uint32_t bits = 0;
                        std::memcpy(&bits, &value.value.f32_value, sizeof(bits));
                        payload = bits;
                        break;
                    }
                    case kTagF64: std::memcpy(&payload, &value.value.f64_value, sizeof(payload)); break;
                    default: break;
                }
            }
            write_u64_le(result_bytes + 4, payload);
            write_u32_le(result_bytes + 12, required_length);
        }
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeSetSandboxRoot(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject utf8_path) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    std::uint8_t *bytes = nullptr;
    std::size_t len = 0;
    if (!direct_buffer(env, utf8_path, &bytes, &len) || len > 4096) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    NexaByteSlice slice{bytes, static_cast<std::uint32_t>(len)};
    return status(nexa_runtime_set_sandbox_root_v1(
        reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
        slice));
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeSetEnvMetrics(
    JNIEnv *,
    jclass,
    jlong runtime_handle,
    jdouble screen_width,
    jdouble screen_height,
    jboolean is_dark_mode,
    jboolean can_go_back,
    jdouble inset_top,
    jdouble inset_bottom,
    jdouble inset_leading,
    jdouble inset_trailing) noexcept {
    return status(nexa_runtime_set_env_metrics_v1(
        reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
        screen_width,
        screen_height,
        is_dark_mode ? 1 : 0,
        can_go_back ? 1 : 0,
        inset_top,
        inset_bottom,
        inset_leading,
        inset_trailing));
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeStartAsync(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jlong function_id,
    jobject encoded_arguments,
    jint argument_count,
    jobject encoded_owner,
    jobject output_task,
    jobject output_completed) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0 || function_id < 0 ||
        static_cast<std::uint64_t>(function_id) > std::numeric_limits<std::uint32_t>::max() ||
        argument_count < 0 || static_cast<std::size_t>(argument_count) > kMaxAsyncValueCount) {
        return status(NEXA_FFI_INVALID_COUNT);
    }

    std::uint8_t *arguments = nullptr;
    std::uint8_t *owner_bytes = nullptr;
    std::uint8_t *task_bytes = nullptr;
    std::uint8_t *completed_byte = nullptr;
    std::size_t argument_capacity = 0;
    std::size_t owner_capacity = 0;
    std::size_t task_capacity = 0;
    std::size_t completed_capacity = 0;
    if (!direct_buffer(env, encoded_arguments, &arguments, &argument_capacity) ||
        !direct_buffer(env, encoded_owner, &owner_bytes, &owner_capacity) ||
        !direct_buffer(env, output_task, &task_bytes, &task_capacity) ||
        !direct_buffer(env, output_completed, &completed_byte, &completed_capacity) ||
        owner_capacity != kAsyncTaskOwnerBytes || task_capacity != kAsyncTaskTokenBytes ||
        completed_capacity != 1 || argument_capacity > kMaxAsyncPayloadBytes ||
        (argument_capacity > 0 && arguments == nullptr) || owner_bytes == nullptr ||
        task_bytes == nullptr || completed_byte == nullptr ||
        ranges_overlap(arguments, argument_capacity, owner_bytes, owner_capacity) ||
        ranges_overlap(arguments, argument_capacity, task_bytes, task_capacity) ||
        ranges_overlap(arguments, argument_capacity, completed_byte, completed_capacity) ||
        ranges_overlap(owner_bytes, owner_capacity, task_bytes, task_capacity) ||
        ranges_overlap(owner_bytes, owner_capacity, completed_byte, completed_capacity) ||
        ranges_overlap(task_bytes, task_capacity, completed_byte, completed_capacity)) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    std::memset(task_bytes, 0, task_capacity);
    completed_byte[0] = 0;

    try {
        std::vector<OwnedAsyncValue> owned_values;
        std::vector<NexaValueV1> records;
        if (!decode_async_values(
                arguments,
                argument_capacity,
                static_cast<std::uint32_t>(argument_count),
                &owned_values,
                &records)) {
            return status(NEXA_FFI_INVALID_VALUE);
        }
        const NexaTaskOwnerV1 owner = decode_task_owner(owner_bytes);
        NexaTaskTokenV1 task{};
        std::uint8_t completed = 0;
        const auto ffi_status = nexa_runtime_start_async_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            static_cast<std::uint32_t>(function_id),
            records.empty() ? nullptr : records.data(),
            static_cast<std::uint32_t>(records.size()),
            &owner,
            &task,
            &completed);
        if (ffi_status == NEXA_FFI_OK) {
            if (completed > 1) return status(NEXA_FFI_INVALID_VALUE);
            encode_task_token(task_bytes, task);
            completed_byte[0] = completed;
        }
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativePollEffect(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject output_effect,
    jobject output_required_length) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0) return status(NEXA_FFI_INVALID_VALUE);
    std::uint8_t *effect_bytes = nullptr;
    std::uint8_t *required_bytes = nullptr;
    std::size_t effect_capacity = 0;
    std::size_t required_capacity = 0;
    if (!direct_buffer(env, output_effect, &effect_bytes, &effect_capacity) ||
        !direct_buffer(env, output_required_length, &required_bytes, &required_capacity) ||
        effect_capacity > kMaxAsyncEffectBytes || required_capacity != sizeof(std::uint32_t) ||
        (effect_capacity > 0 && effect_bytes == nullptr) || required_bytes == nullptr ||
        ranges_overlap(effect_bytes, effect_capacity, required_bytes, required_capacity)) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    write_u32_le(required_bytes, 0);

    try {
        std::uint32_t required_length = 0;
        const auto ffi_status = nexa_runtime_poll_effect_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            effect_bytes,
            static_cast<std::uint32_t>(effect_capacity),
            &required_length);
        write_u32_le(required_bytes, required_length);
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeResumeAsync(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject encoded_effect_token,
    jobject encoded_result,
    jlong error_code,
    jobject output_completed) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0 || error_code < 0 ||
        static_cast<std::uint64_t>(error_code) > std::numeric_limits<std::uint32_t>::max()) {
        return status(NEXA_FFI_INVALID_VALUE);
    }

    std::uint8_t *effect_token_bytes = nullptr;
    std::uint8_t *result_bytes = nullptr;
    std::uint8_t *completed_byte = nullptr;
    std::size_t effect_token_capacity = 0;
    std::size_t result_capacity = 0;
    std::size_t completed_capacity = 0;
    if (!direct_buffer(env, encoded_effect_token, &effect_token_bytes, &effect_token_capacity) ||
        !direct_buffer(env, output_completed, &completed_byte, &completed_capacity) ||
        effect_token_capacity != kAsyncEffectTokenBytes || completed_capacity != 1 ||
        effect_token_bytes == nullptr || completed_byte == nullptr) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (encoded_result != nullptr &&
        !direct_buffer(env, encoded_result, &result_bytes, &result_capacity)) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if ((error_code != 0 && encoded_result != nullptr) || result_capacity > kMaxAsyncPayloadBytes ||
        ranges_overlap(effect_token_bytes, effect_token_capacity, result_bytes, result_capacity) ||
        ranges_overlap(effect_token_bytes, effect_token_capacity, completed_byte, completed_capacity) ||
        ranges_overlap(result_bytes, result_capacity, completed_byte, completed_capacity)) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    completed_byte[0] = 0;

    try {
        NexaEffectTokenV1 effect = decode_effect_token(effect_token_bytes);
        std::vector<OwnedAsyncValue> owned_values;
        std::vector<NexaValueV1> records;
        const NexaValueV1 *result = nullptr;
        if (encoded_result != nullptr) {
            if (!decode_async_values(result_bytes, result_capacity, 1, &owned_values, &records) ||
                records.size() != 1) {
                return status(NEXA_FFI_INVALID_VALUE);
            }
            result = records.data();
        }
        std::uint8_t completed = 0;
        const auto ffi_status = nexa_runtime_resume_async_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            &effect,
            result,
            static_cast<std::uint32_t>(error_code),
            &completed);
        if (ffi_status == NEXA_FFI_OK) {
            if (completed > 1) return status(NEXA_FFI_INVALID_VALUE);
            completed_byte[0] = completed;
        }
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeCancelTask(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject encoded_task_token) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0) return status(NEXA_FFI_INVALID_VALUE);
    std::uint8_t *task_token_bytes = nullptr;
    std::size_t task_token_capacity = 0;
    if (!direct_buffer(env, encoded_task_token, &task_token_bytes, &task_token_capacity) ||
        task_token_capacity != kAsyncTaskTokenBytes || task_token_bytes == nullptr) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    try {
        const NexaTaskTokenV1 task = decode_task_token(task_token_bytes);
        const auto ffi_status = nexa_runtime_cancel_task_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            &task);
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeDefineBinding(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jlong node_id,
    jint binding_id,
    jint value_tag,
    jint nullable) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0 || value_tag < 0 || value_tag > 7 ||
        nullable < 0 || nullable > 1) {
        return status(NEXA_FFI_INVALID_VALUE);
    }
    try {
        return status(nexa_runtime_define_binding_v1(
            reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(runtime_handle)),
            static_cast<std::uint64_t>(node_id),
            static_cast<std::uint32_t>(binding_id),
            static_cast<std::uint8_t>(value_tag),
            static_cast<std::uint8_t>(nullable)));
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeApplyBatch(
    JNIEnv *env,
    jclass,
    jlong runtime_handle,
    jobject encoded_batch,
    jint update_count,
    jlong program_generation) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (runtime_handle == 0 || encoded_batch == nullptr || update_count < 0 ||
        static_cast<std::uint32_t>(update_count) > kMaxUpdateCount) {
        return status(NEXA_FFI_INVALID_COUNT);
    }

    const jlong direct_capacity = env->GetDirectBufferCapacity(encoded_batch);
    if (env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if (direct_capacity < 0) return status(NEXA_FFI_INVALID_VALUE);

    const auto count = static_cast<std::size_t>(update_count);
    if (count > std::numeric_limits<std::size_t>::max() / kWireRecordBytes) {
        return status(NEXA_FFI_INVALID_COUNT);
    }
    const std::size_t records_bytes = count * kWireRecordBytes;
    const auto capacity = static_cast<std::uint64_t>(direct_capacity);
    if (capacity > records_bytes + kMaxVariableBytes || records_bytes > capacity) {
        return status(NEXA_FFI_INVALID_COUNT);
    }
    if (count == 0 && capacity != 0) return status(NEXA_FFI_INVALID_COUNT);

    auto *buffer = static_cast<std::uint8_t *>(env->GetDirectBufferAddress(encoded_batch));
    if (env->ExceptionCheck()) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_VALUE);
    }
    if ((capacity > 0 && buffer == nullptr) ||
        (buffer != nullptr && reinterpret_cast<std::uintptr_t>(buffer) % alignof(NexaBindingUpdate) != 0)) {
        return status(NEXA_FFI_INVALID_VALUE);
    }

    try {
        std::vector<NexaBindingUpdate> updates(count);
        std::size_t variable_bytes = 0;
        for (std::size_t index = 0; index < count; ++index) {
            const std::size_t offset = index * kWireRecordBytes;
            if (!read_wire_update(buffer, static_cast<std::size_t>(capacity), records_bytes,
                                  offset, &variable_bytes, &updates[index])) {
                return status(NEXA_FFI_INVALID_VALUE);
            }
        }
        const auto *typed_runtime = reinterpret_cast<NexaRuntime *>(
            static_cast<std::uintptr_t>(runtime_handle));
        const auto *typed_updates = updates.empty() ? nullptr : updates.data();
        const auto ffi_status = nexa_runtime_apply_binding_updates_v1(
            const_cast<NexaRuntime *>(typed_runtime),
            typed_updates,
            static_cast<std::uint32_t>(count),
            static_cast<std::uint64_t>(program_generation));
        if (env->ExceptionCheck()) {
            clear_pending_exception(env);
            return status(NEXA_FFI_INVALID_VALUE);
        }
        return status(ffi_status);
    } catch (const std::bad_alloc &) {
        clear_pending_exception(env);
        return status(NEXA_FFI_INVALID_COUNT);
    } catch (...) {
        clear_pending_exception(env);
        return status(NEXA_FFI_PANIC);
    }
}

namespace {
NexaRuntime *runtime_pointer(jlong handle) noexcept {
    return reinterpret_cast<NexaRuntime *>(static_cast<std::uintptr_t>(handle));
}
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeEnableNavigation(JNIEnv *, jclass, jlong handle) noexcept {
    return status(nexa_runtime_enable_navigation_v1(runtime_pointer(handle)));
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeNavigationReturnId(
    JNIEnv *, jclass, jlong handle, jint capability) noexcept {
    return static_cast<jint>(nexa_runtime_navigation_return_id_v1(runtime_pointer(handle), static_cast<std::uint32_t>(capability)));
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeDefineTyped(
    JNIEnv *env, jclass, jlong handle, jint id, jobject name, jint abi, jobject types, jint split, jint flags) noexcept {
    std::uint8_t *stable = nullptr, *bytes = nullptr;
    std::size_t n = 0, size = 0;
    if (!direct_buffer(env, name, &stable, &n) || !direct_buffer(env, types, &bytes, &size) ||
        n > 128 || split < 0 || split > 1024 || static_cast<std::size_t>(split) > size ||
        size > 1280 || flags < 0 || flags > 3) return status(NEXA_FFI_INVALID_VALUE);
    return status(nexa_runtime_define_capability_typed_v1(runtime_pointer(handle), static_cast<std::uint32_t>(id),
        stable, static_cast<std::uint32_t>(n), static_cast<std::uint32_t>(abi), bytes, static_cast<std::uint32_t>(split),
        size ? bytes + split : nullptr, static_cast<std::uint32_t>(size) - static_cast<std::uint32_t>(split),
        static_cast<std::uint8_t>(flags)));
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeResumeGeneric(
    JNIEnv *env, jclass, jlong handle, jobject token, jint kind, jint tag, jobject payload, jobject done) noexcept {
    std::uint8_t *raw = nullptr, *bytes = nullptr, *completed = nullptr;
    std::size_t n = 0, size = 0, count = 0;
    if (!direct_buffer(env, token, &raw, &n) || n != kAsyncEffectTokenBytes ||
        !direct_buffer(env, payload, &bytes, &size) || size > kMaxAsyncPayloadBytes ||
        !direct_buffer(env, done, &completed, &count) || count != 1 || kind < 0 || kind > 3 || tag < 0 || tag > 8 ||
        ranges_overlap(bytes, size, completed, count) || ranges_overlap(raw, n, completed, count))
        return status(NEXA_FFI_INVALID_VALUE);
    const auto effect = decode_effect_token(raw);
    const auto len = static_cast<std::uint32_t>(size);
    const auto type = static_cast<std::uint8_t>(tag);
    return status(nexa_runtime_resume_async_generic_v1(runtime_pointer(handle), &effect, static_cast<std::uint8_t>(kind),
        kind == 0 ? type : 0, kind == 0 ? bytes : nullptr, kind == 0 ? len : 0,
        kind >= 2 ? type : 0, kind >= 2 ? bytes : nullptr, kind >= 2 ? len : 0, completed));
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativePollNavigation(
    JNIEnv *env, jclass, jlong handle, jobject output, jobject required) noexcept {
    std::uint8_t *bytes = nullptr, *length = nullptr;
    std::size_t size = 0, count = 0;
    if ((output && !direct_buffer(env, output, &bytes, &size)) || size > kMaxAsyncPayloadBytes + 160 ||
        !direct_buffer(env, required, &length, &count) || count != 4 || ranges_overlap(bytes, size, length, count))
        return status(NEXA_FFI_INVALID_VALUE);
    std::uint32_t needed = 0;
    const auto result = nexa_runtime_poll_navigation_event_v1(runtime_pointer(handle), bytes,
        static_cast<std::uint32_t>(size), &needed);
    write_u32_le(length, needed);
    return status(result);
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableBindings_nativeCopyState(
    JNIEnv *env, jclass, jlong handle, jlong generation, jlong revision, jobject output) noexcept {
    std::uint8_t *bytes = nullptr;
    std::size_t size = 0;
    if (!direct_buffer(env, output, &bytes, &size) || size > 16 * 1024 * 1024)
        return status(NEXA_FFI_INVALID_VALUE);
    return status(nexa_runtime_copy_state_snapshot_v1(runtime_pointer(handle), static_cast<std::uint64_t>(generation),
        static_cast<std::uint64_t>(revision), bytes, static_cast<std::uint32_t>(size)));
}
