#include <jni.h>

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <limits>
#include <vector>

#include "nexa_runtime_ffi.h"

#ifndef NEXA_ENABLE_OTA_STORE
#error "NexaUpdateStore JNI requires the ota-store FFI feature"
#endif

namespace {

constexpr std::size_t kUpdateSelectionBytes = 112;
constexpr std::size_t kUpdateCopyLengthsBytes = 16;
constexpr std::uint32_t kMaxTrustedKeys = 256;
constexpr std::uint32_t kMaxAllowedCapabilities = 512;
constexpr std::size_t kMaxConfigBytes = 1024 * 1024;
constexpr std::size_t kMaxBaselineBytes = 64 * 1024 * 1024;
constexpr std::size_t kMaxBundleBytes = 272 * 1024 * 1024;
constexpr std::size_t kMaxTufRootBytes = 1024 * 1024;
constexpr std::size_t kMaxTufUrlBytes = 4096;
constexpr std::size_t kMaxTufTargetNameBytes = 1024;
constexpr std::size_t kMaxProgramBytes = 64 * 1024 * 1024;
constexpr std::size_t kMaxResourceFrameBytes = 272 * 1024 * 1024;

static_assert(sizeof(NexaByteSlice) == 16);
static_assert(sizeof(NexaTrustedBundleKeyV1) == 72);
static_assert(sizeof(NexaAllowedCapabilityV1) == 24);
static_assert(sizeof(NexaUpdateStoreConfigV1) == 160);
static_assert(sizeof(NexaUpdateSelectionV1) == kUpdateSelectionBytes);

struct BufferView {
    std::uint8_t *data = nullptr;
    std::size_t capacity = 0;
};

void clear_exception(JNIEnv *env) noexcept {
    if (env != nullptr && env->ExceptionCheck()) env->ExceptionClear();
}

jint update_status(NexaUpdateStatusV1 value) noexcept {
    return static_cast<jint>(value);
}

bool direct_buffer(JNIEnv *env, jobject buffer, BufferView *view, bool nullable = false) noexcept {
    if (view == nullptr) return false;
    *view = {};
    if (buffer == nullptr) return nullable;
    if (env == nullptr) return false;
    const jlong capacity = env->GetDirectBufferCapacity(buffer);
    if (env->ExceptionCheck()) {
        clear_exception(env);
        return false;
    }
    if (capacity < 0) return false;
    auto *data = static_cast<std::uint8_t *>(env->GetDirectBufferAddress(buffer));
    if (env->ExceptionCheck()) {
        clear_exception(env);
        return false;
    }
    if (capacity > 0 && data == nullptr) return false;
    view->data = data;
    view->capacity = static_cast<std::size_t>(capacity);
    return true;
}

bool valid_slice(const BufferView &view, std::size_t maximum, bool nonempty) noexcept {
    return view.capacity <= maximum && (!nonempty || view.capacity != 0) &&
        (view.capacity == 0 || view.data != nullptr);
}

bool overlaps(const BufferView &left, std::size_t left_length,
              const BufferView &right, std::size_t right_length) noexcept {
    if (left_length == 0 || right_length == 0 || left.data == nullptr || right.data == nullptr) return false;
    const auto left_start = reinterpret_cast<std::uintptr_t>(left.data);
    const auto right_start = reinterpret_cast<std::uintptr_t>(right.data);
    if (left_length > std::numeric_limits<std::uintptr_t>::max() - left_start ||
        right_length > std::numeric_limits<std::uintptr_t>::max() - right_start) return true;
    const auto left_end = left_start + left_length;
    const auto right_end = right_start + right_length;
    return left_start < right_end && right_start < left_end;
}

void write_u64_le(std::uint8_t *output, std::uint64_t value) noexcept {
    for (std::size_t index = 0; index < 8; ++index) {
        output[index] = static_cast<std::uint8_t>(value >> (index * 8));
    }
}

bool read_long_array(JNIEnv *env, jlongArray array, std::vector<jlong> *values) {
    if (array == nullptr || values == nullptr) return false;
    const jsize count = env->GetArrayLength(array);
    if (env->ExceptionCheck() || count < 0) {
        clear_exception(env);
        return false;
    }
    values->resize(static_cast<std::size_t>(count));
    if (count > 0) env->GetLongArrayRegion(array, 0, count, values->data());
    if (env->ExceptionCheck()) {
        clear_exception(env);
        return false;
    }
    return true;
}

bool read_int_array(JNIEnv *env, jintArray array, std::vector<jint> *values) {
    if (array == nullptr || values == nullptr) return false;
    const jsize count = env->GetArrayLength(array);
    if (env->ExceptionCheck() || count < 0) {
        clear_exception(env);
        return false;
    }
    values->resize(static_cast<std::size_t>(count));
    if (count > 0) env->GetIntArrayRegion(array, 0, count, values->data());
    if (env->ExceptionCheck()) {
        clear_exception(env);
        return false;
    }
    return true;
}

bool read_boolean_array(JNIEnv *env, jbooleanArray array, std::vector<jboolean> *values) {
    if (array == nullptr || values == nullptr) return false;
    const jsize count = env->GetArrayLength(array);
    if (env->ExceptionCheck() || count < 0) {
        clear_exception(env);
        return false;
    }
    values->resize(static_cast<std::size_t>(count));
    if (count > 0) env->GetBooleanArrayRegion(array, 0, count, values->data());
    if (env->ExceptionCheck()) {
        clear_exception(env);
        return false;
    }
    return true;
}

bool direct_buffer_array(
    JNIEnv *env,
    jobjectArray buffers,
    std::uint32_t maximum_count,
    std::size_t maximum_bytes,
    bool require_nonempty,
    std::vector<BufferView> *views) {
    if (buffers == nullptr || views == nullptr) return false;
    const jsize count = env->GetArrayLength(buffers);
    if (env->ExceptionCheck() || count < 0 || static_cast<std::uint32_t>(count) > maximum_count) {
        clear_exception(env);
        return false;
    }
    views->clear();
    views->reserve(static_cast<std::size_t>(count));
    for (jsize index = 0; index < count; ++index) {
        jobject item = env->GetObjectArrayElement(buffers, index);
        if (env->ExceptionCheck() || item == nullptr) {
            clear_exception(env);
            if (item != nullptr) env->DeleteLocalRef(item);
            return false;
        }
        BufferView view;
        const bool ok = direct_buffer(env, item, &view) && valid_slice(view, maximum_bytes, require_nonempty);
        env->DeleteLocalRef(item);
        if (!ok) return false;
        views->push_back(view);
    }
    return true;
}

template <typename CopyCall>
jint copy_artifact(JNIEnv *env,
                   jlong store_handle,
                   jobject program_object,
                   jobject required_object,
                   jobject resource_object,
                   CopyCall call) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_exception(env);
        return update_status(NEXA_UPDATE_INVALID_VALUE);
    }
    if (store_handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    BufferView program;
    BufferView required;
    BufferView resources;
    if (!direct_buffer(env, program_object, &program, true) ||
        !direct_buffer(env, required_object, &required) ||
        !direct_buffer(env, resource_object, &resources, true) ||
        required.capacity < kUpdateCopyLengthsBytes ||
        program.capacity > kMaxProgramBytes || resources.capacity > kMaxResourceFrameBytes ||
        (program.capacity > 0 && program.data == nullptr) ||
        (resources.capacity > 0 && resources.data == nullptr) ||
        overlaps(program, program.capacity, resources, resources.capacity) ||
        overlaps(program, program.capacity, required, required.capacity) ||
        overlaps(resources, resources.capacity, required, required.capacity)) {
        return update_status(NEXA_UPDATE_INVALID_VALUE);
    }

    std::uint64_t required_program = 0;
    std::uint64_t required_resources = 0;
    const auto status = call(
        reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(store_handle)),
        program.data,
        static_cast<std::uint64_t>(program.capacity),
        &required_program,
        resources.data,
        static_cast<std::uint64_t>(resources.capacity),
        &required_resources);
    write_u64_le(required.data, required_program);
    write_u64_le(required.data + 8, required_resources);
    return update_status(status);
}

}  // namespace

static jint open_update_store(
    JNIEnv *env,
    jobject private_directory,
    jobject embedded_baseline,
    jlong baseline_release_sequence,
    jint activation_policy,
    jobject app_id,
    jobject channel,
    jobject host_id,
    jint vm_abi,
    jint render_contract,
    jint bytecode_major,
    jint bytecode_minor,
    jlong minimum_release_sequence,
    jobjectArray trusted_key_ids,
    jobjectArray trusted_key_public_keys,
    jlongArray trusted_key_valid_from,
    jlongArray trusted_key_revoked_at,
    jbooleanArray trusted_key_has_revoked_at,
    jobjectArray allowed_capability_ids,
    jintArray allowed_capability_abis,
    jobject out_store,
    jobject protected_cohort_directory) noexcept {
    if (env == nullptr || env->ExceptionCheck()) {
        clear_exception(env);
        return update_status(NEXA_UPDATE_INVALID_VALUE);
    }
    BufferView directory;
    BufferView baseline;
    BufferView app;
    BufferView channel_view;
    BufferView host;
    BufferView output;
    if (!direct_buffer(env, private_directory, &directory) ||
        !direct_buffer(env, embedded_baseline, &baseline) ||
        !direct_buffer(env, app_id, &app) || !direct_buffer(env, channel, &channel_view) ||
        !direct_buffer(env, host_id, &host) || !direct_buffer(env, out_store, &output) ||
        !valid_slice(directory, kMaxConfigBytes, true) ||
        !valid_slice(baseline, kMaxBaselineBytes, true) ||
        !valid_slice(app, kMaxConfigBytes, true) || !valid_slice(channel_view, kMaxConfigBytes, true) ||
        !valid_slice(host, kMaxConfigBytes, true) || output.capacity < sizeof(std::uint64_t) ||
        directory.capacity > UINT32_MAX || baseline.capacity > UINT32_MAX ||
        app.capacity > UINT32_MAX || channel_view.capacity > UINT32_MAX || host.capacity > UINT32_MAX ||
        activation_policy < 0 || activation_policy > 1 || vm_abi < 0 ||
        render_contract < 0 || render_contract > 0xffff || bytecode_major < 0 ||
        bytecode_major > 0xffff || bytecode_minor < 0 || bytecode_minor > 0xffff) {
        return update_status(NEXA_UPDATE_INVALID_VALUE);
    }
    std::memset(output.data, 0, sizeof(std::uint64_t));

    try {
        std::vector<BufferView> key_id_views;
        std::vector<BufferView> key_public_views;
        std::vector<BufferView> capability_views;
        if (!direct_buffer_array(env, trusted_key_ids, kMaxTrustedKeys, kMaxConfigBytes, true, &key_id_views) ||
            !direct_buffer_array(env, trusted_key_public_keys, kMaxTrustedKeys, 32, true, &key_public_views) ||
            key_id_views.size() != key_public_views.size() ||
            !direct_buffer_array(env, allowed_capability_ids, kMaxAllowedCapabilities, kMaxConfigBytes, true, &capability_views)) {
            return update_status(NEXA_UPDATE_INVALID_COUNT);
        }
        std::vector<jlong> key_valid_from;
        std::vector<jlong> key_revoked_at;
        std::vector<jboolean> key_has_revoked_at;
        std::vector<jint> capability_abis;
        if (!read_long_array(env, trusted_key_valid_from, &key_valid_from) ||
            !read_long_array(env, trusted_key_revoked_at, &key_revoked_at) ||
            !read_boolean_array(env, trusted_key_has_revoked_at, &key_has_revoked_at) ||
            !read_int_array(env, allowed_capability_abis, &capability_abis) ||
            key_valid_from.size() != key_id_views.size() || key_revoked_at.size() != key_id_views.size() ||
            key_has_revoked_at.size() != key_id_views.size() || capability_abis.size() != capability_views.size()) {
            return update_status(NEXA_UPDATE_INVALID_COUNT);
        }

        std::vector<NexaTrustedBundleKeyV1> keys(key_id_views.size());
        for (std::size_t index = 0; index < keys.size(); ++index) {
            if (key_public_views[index].capacity != 32 || key_has_revoked_at[index] > 1 ||
                (!key_has_revoked_at[index] && key_revoked_at[index] != 0)) {
                return update_status(NEXA_UPDATE_INVALID_VALUE);
            }
            auto &key = keys[index];
            key.key_id = NexaByteSlice{key_id_views[index].data, static_cast<std::uint32_t>(key_id_views[index].capacity)};
            std::memcpy(key.public_key, key_public_views[index].data, sizeof(key.public_key));
            key.valid_from_sequence = static_cast<std::uint64_t>(key_valid_from[index]);
            key.revoked_at_sequence = static_cast<std::uint64_t>(key_revoked_at[index]);
            key.has_revoked_at = static_cast<std::uint8_t>(key_has_revoked_at[index]);
        }
        std::vector<NexaAllowedCapabilityV1> capabilities(capability_views.size());
        for (std::size_t index = 0; index < capabilities.size(); ++index) {
            if (capability_abis[index] < 0) return update_status(NEXA_UPDATE_INVALID_VALUE);
            capabilities[index] = NexaAllowedCapabilityV1{
                NexaByteSlice{capability_views[index].data, static_cast<std::uint32_t>(capability_views[index].capacity)},
                static_cast<std::uint32_t>(capability_abis[index]),
                0,
            };
        }

        NexaUpdateStoreConfigV1 config{};
        config.struct_size = sizeof(config);
        config.version = 1;
        config.private_directory = NexaByteSlice{directory.data, static_cast<std::uint32_t>(directory.capacity)};
        config.embedded_baseline = NexaByteSlice{baseline.data, static_cast<std::uint32_t>(baseline.capacity)};
        config.baseline_release_sequence = static_cast<std::uint64_t>(baseline_release_sequence);
        config.activation_policy = static_cast<std::uint8_t>(activation_policy);
        config.platform = 2;  // Android host.
        config.app_id = NexaByteSlice{app.data, static_cast<std::uint32_t>(app.capacity)};
        config.channel = NexaByteSlice{channel_view.data, static_cast<std::uint32_t>(channel_view.capacity)};
        config.host_id = NexaByteSlice{host.data, static_cast<std::uint32_t>(host.capacity)};
        config.vm_abi = static_cast<std::uint32_t>(vm_abi);
        config.render_contract = static_cast<std::uint16_t>(render_contract);
        config.bytecode_major = static_cast<std::uint16_t>(bytecode_major);
        config.bytecode_minor = static_cast<std::uint16_t>(bytecode_minor);
        config.minimum_release_sequence = static_cast<std::uint64_t>(minimum_release_sequence);
        config.trusted_keys = keys.empty() ? nullptr : keys.data();
        config.trusted_key_count = static_cast<std::uint32_t>(keys.size());
        config.allowed_capabilities = capabilities.empty() ? nullptr : capabilities.data();
        config.allowed_capability_count = static_cast<std::uint32_t>(capabilities.size());

        NexaUpdateStore *store = nullptr;
        BufferView protected_cohort;
        if (protected_cohort_directory != nullptr &&
            (!direct_buffer(env, protected_cohort_directory, &protected_cohort) ||
             !valid_slice(protected_cohort, kMaxConfigBytes, true) ||
             protected_cohort.capacity > UINT32_MAX)) {
            return update_status(NEXA_UPDATE_INVALID_VALUE);
        }
        const auto status = protected_cohort_directory == nullptr
            ? nexa_update_store_open_v1(&config, &store)
            : nexa_update_store_open_with_cohort_directory_v1(
                &config,
                NexaByteSlice{protected_cohort.data, static_cast<std::uint32_t>(protected_cohort.capacity)},
                &store);
        if (status == NEXA_UPDATE_OK && store == nullptr) return update_status(NEXA_UPDATE_PANIC);
        if (status == NEXA_UPDATE_OK) {
            const auto handle = static_cast<std::uint64_t>(reinterpret_cast<std::uintptr_t>(store));
            write_u64_le(output.data, handle);
        }
        return update_status(status);
    } catch (...) {
        clear_exception(env);
        return update_status(NEXA_UPDATE_PANIC);
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeOpen(
    JNIEnv *env,
    jclass,
    jobject private_directory,
    jobject embedded_baseline,
    jlong baseline_release_sequence,
    jint activation_policy,
    jobject app_id,
    jobject channel,
    jobject host_id,
    jint vm_abi,
    jint render_contract,
    jint bytecode_major,
    jint bytecode_minor,
    jlong minimum_release_sequence,
    jobjectArray trusted_key_ids,
    jobjectArray trusted_key_public_keys,
    jlongArray trusted_key_valid_from,
    jlongArray trusted_key_revoked_at,
    jbooleanArray trusted_key_has_revoked_at,
    jobjectArray allowed_capability_ids,
    jintArray allowed_capability_abis,
    jobject out_store) noexcept {
    return open_update_store(
        env,
        private_directory,
        embedded_baseline,
        baseline_release_sequence,
        activation_policy,
        app_id,
        channel,
        host_id,
        vm_abi,
        render_contract,
        bytecode_major,
        bytecode_minor,
        minimum_release_sequence,
        trusted_key_ids,
        trusted_key_public_keys,
        trusted_key_valid_from,
        trusted_key_revoked_at,
        trusted_key_has_revoked_at,
        allowed_capability_ids,
        allowed_capability_abis,
        out_store,
        nullptr);
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeOpenWithCohortDirectory(
    JNIEnv *env,
    jclass,
    jobject private_directory,
    jobject embedded_baseline,
    jlong baseline_release_sequence,
    jint activation_policy,
    jobject app_id,
    jobject channel,
    jobject host_id,
    jint vm_abi,
    jint render_contract,
    jint bytecode_major,
    jint bytecode_minor,
    jlong minimum_release_sequence,
    jobjectArray trusted_key_ids,
    jobjectArray trusted_key_public_keys,
    jlongArray trusted_key_valid_from,
    jlongArray trusted_key_revoked_at,
    jbooleanArray trusted_key_has_revoked_at,
    jobjectArray allowed_capability_ids,
    jintArray allowed_capability_abis,
    jobject out_store,
    jobject protected_cohort_directory) noexcept {
    return open_update_store(
        env,
        private_directory,
        embedded_baseline,
        baseline_release_sequence,
        activation_policy,
        app_id,
        channel,
        host_id,
        vm_abi,
        render_contract,
        bytecode_major,
        bytecode_minor,
        minimum_release_sequence,
        trusted_key_ids,
        trusted_key_public_keys,
        trusted_key_valid_from,
        trusted_key_revoked_at,
        trusted_key_has_revoked_at,
        allowed_capability_ids,
        allowed_capability_abis,
        out_store,
        protected_cohort_directory);
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeStageBundle(
    JNIEnv *env, jclass, jlong handle, jobject bundle, jobject out_sequence) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return update_status(NEXA_UPDATE_INVALID_VALUE); }
    if (handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    BufferView input; BufferView output;
    if (!direct_buffer(env, bundle, &input) || !direct_buffer(env, out_sequence, &output) ||
        !valid_slice(input, kMaxBundleBytes, true) || input.capacity > UINT32_MAX || output.capacity < 8) {
        return update_status(NEXA_UPDATE_INVALID_VALUE);
    }
    std::uint64_t sequence = 0;
    try {
        const auto status = nexa_update_store_stage_bundle_v1(
            reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle)), input.data,
            static_cast<std::uint32_t>(input.capacity), &sequence);
        write_u64_le(output.data, sequence);
        return update_status(status);
    } catch (...) { clear_exception(env); return update_status(NEXA_UPDATE_PANIC); }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeStageTufTarget(
    JNIEnv *env, jclass, jlong handle, jobject trusted_root, jobject metadata_url,
    jobject targets_url, jobject target_name, jobject out_sequence) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return update_status(NEXA_UPDATE_INVALID_VALUE); }
    if (handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    BufferView root; BufferView metadata; BufferView targets; BufferView name; BufferView output;
    if (!direct_buffer(env, trusted_root, &root) || !direct_buffer(env, metadata_url, &metadata) ||
        !direct_buffer(env, targets_url, &targets) || !direct_buffer(env, target_name, &name) ||
        !direct_buffer(env, out_sequence, &output) ||
        !valid_slice(root, kMaxTufRootBytes, true) || !valid_slice(metadata, kMaxTufUrlBytes, true) ||
        !valid_slice(targets, kMaxTufUrlBytes, true) || !valid_slice(name, kMaxTufTargetNameBytes, true) ||
        output.capacity < 8) {
        return update_status(NEXA_UPDATE_INVALID_VALUE);
    }
    NexaByteSlice root_slice{root.data, static_cast<std::uint32_t>(root.capacity)};
    NexaByteSlice metadata_slice{metadata.data, static_cast<std::uint32_t>(metadata.capacity)};
    NexaByteSlice targets_slice{targets.data, static_cast<std::uint32_t>(targets.capacity)};
    NexaByteSlice name_slice{name.data, static_cast<std::uint32_t>(name.capacity)};
    std::uint64_t sequence = 0;
    try {
        const auto status = nexa_update_store_stage_tuf_target_v1(
            reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle)),
            root_slice, metadata_slice, targets_slice, name_slice, &sequence);
        write_u64_le(output.data, sequence);
        return update_status(status);
    } catch (...) { clear_exception(env); return update_status(NEXA_UPDATE_PANIC); }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeSelectStartup(
    JNIEnv *env, jclass, jlong handle, jobject out_selection) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return update_status(NEXA_UPDATE_INVALID_VALUE); }
    if (handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    BufferView output;
    if (!direct_buffer(env, out_selection, &output)) return update_status(NEXA_UPDATE_INVALID_VALUE);
    if (output.capacity < kUpdateSelectionBytes) return update_status(NEXA_UPDATE_BUFFER_TOO_SMALL);
    NexaUpdateSelectionV1 selection{};
    try {
        const auto status = nexa_update_store_select_startup_v1(
            reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle)), &selection);
        if (status == NEXA_UPDATE_OK) std::memcpy(output.data, &selection, sizeof(selection));
        return update_status(status);
    } catch (...) { clear_exception(env); return update_status(NEXA_UPDATE_PANIC); }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeCopySelected(
    JNIEnv *env, jclass, jlong handle, jlong token, jobject program, jobject required, jobject resources) noexcept {
    return copy_artifact(env, handle, program, required, resources,
        [token](NexaUpdateStore *store, std::uint8_t *program_data, std::uint64_t program_capacity,
                std::uint64_t *required_program, std::uint8_t *resource_data, std::uint64_t resource_capacity,
                std::uint64_t *required_resources) {
            return nexa_update_store_copy_selected_v1(store, static_cast<std::uint64_t>(token),
                program_data, program_capacity, required_program, resource_data, resource_capacity, required_resources);
        });
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeCopyCandidate(
    JNIEnv *env, jclass, jlong handle, jobject program, jobject required, jobject resources) noexcept {
    return copy_artifact(env, handle, program, required, resources,
        [](NexaUpdateStore *store, std::uint8_t *program_data, std::uint64_t program_capacity,
           std::uint64_t *required_program, std::uint8_t *resource_data, std::uint64_t resource_capacity,
           std::uint64_t *required_resources) {
            return nexa_update_store_copy_candidate_v1(store, program_data, program_capacity, required_program,
                resource_data, resource_capacity, required_resources);
        });
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeConfirmHealthy(
    JNIEnv *env, jclass, jlong handle, jlong token) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return update_status(NEXA_UPDATE_INVALID_VALUE); }
    if (handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    try { return update_status(nexa_update_store_confirm_healthy_v1(
        reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle)), static_cast<std::uint64_t>(token))); }
    catch (...) { clear_exception(env); return update_status(NEXA_UPDATE_PANIC); }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeReportActiveFailure(
    JNIEnv *env, jclass, jlong handle) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return update_status(NEXA_UPDATE_INVALID_VALUE); }
    if (handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    try { return update_status(nexa_update_store_report_active_failure_v1(
        reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle)))); }
    catch (...) { clear_exception(env); return update_status(NEXA_UPDATE_PANIC); }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeRollback(
    JNIEnv *env, jclass, jlong handle) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return update_status(NEXA_UPDATE_INVALID_VALUE); }
    if (handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    try { return update_status(nexa_update_store_rollback_v1(
        reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle)))); }
    catch (...) { clear_exception(env); return update_status(NEXA_UPDATE_PANIC); }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativePrepareLive(
    JNIEnv *env, jclass, jlong handle, jint defer_reason, jobject out_ticket) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return update_status(NEXA_UPDATE_INVALID_VALUE); }
    if (handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    BufferView output;
    if (!direct_buffer(env, out_ticket, &output) || output.capacity < 8 || defer_reason < 0 || defer_reason > 6) {
        return update_status(NEXA_UPDATE_INVALID_VALUE);
    }
    std::memset(output.data, 0, 8);
    std::uint64_t ticket = 0;
    try {
        const auto status = nexa_update_store_prepare_live_v1(
            reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle)),
            static_cast<std::uint8_t>(defer_reason), &ticket);
        write_u64_le(output.data, ticket);
        return update_status(status);
    } catch (...) { clear_exception(env); return update_status(NEXA_UPDATE_PANIC); }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeCommitLive(
    JNIEnv *env, jclass, jlong handle, jlong ticket, jobject out_health_token) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return update_status(NEXA_UPDATE_INVALID_VALUE); }
    if (handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    BufferView output;
    if (!direct_buffer(env, out_health_token, &output) || output.capacity < 8) {
        return update_status(NEXA_UPDATE_INVALID_VALUE);
    }
    std::memset(output.data, 0, 8);
    std::uint64_t health_token = 0;
    try {
        const auto status = nexa_update_store_commit_live_v1(
            reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle)),
            static_cast<std::uint64_t>(ticket), &health_token);
        write_u64_le(output.data, health_token);
        return update_status(status);
    } catch (...) { clear_exception(env); return update_status(NEXA_UPDATE_PANIC); }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeImportAotHandoff(
    JNIEnv *env, jclass, jlong handle, jobject handoff, jlong source_release_sequence,
    jlong source_generation, jlong snapshot_revision, jobject source_schema_digest,
    jobject out_token) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return update_status(NEXA_UPDATE_INVALID_VALUE); }
    if (handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    BufferView input; BufferView digest; BufferView output;
    if (!direct_buffer(env, handoff, &input) || !direct_buffer(env, source_schema_digest, &digest) ||
        !direct_buffer(env, out_token, &output) ||
        !valid_slice(input, 32 * 1024 * 1024, true) || input.capacity > UINT32_MAX ||
        digest.capacity != 32 || output.capacity < 8 ||
        source_release_sequence < 0 || source_generation < 0 || snapshot_revision < 0) {
        return update_status(NEXA_UPDATE_INVALID_VALUE);
    }
    std::memset(output.data, 0, 8);
    std::uint64_t token = 0;
    try {
        const auto status = nexa_update_store_import_aot_handoff_v1(
            reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle)), input.data,
            static_cast<std::uint32_t>(input.capacity),
            static_cast<std::uint64_t>(source_release_sequence),
            static_cast<std::uint64_t>(source_generation),
            static_cast<std::uint64_t>(snapshot_revision), digest.data, &token);
        write_u64_le(output.data, token);
        return update_status(status);
    } catch (...) { clear_exception(env); return update_status(NEXA_UPDATE_PANIC); }
}

extern "C" JNIEXPORT jint JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeCopyAotHandoffSnapshot(
    JNIEnv *env, jclass, jlong handle, jlong prepared_token, jobject output_object,
    jobject required_object) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return update_status(NEXA_UPDATE_INVALID_VALUE); }
    if (handle == 0) return update_status(NEXA_UPDATE_NULL_ARGUMENT);
    BufferView output; BufferView required;
    if (!direct_buffer(env, output_object, &output, true) ||
        !direct_buffer(env, required_object, &required) ||
        !valid_slice(output, 32 * 1024 * 1024, false) || required.capacity < 8 ||
        overlaps(output, output.capacity, required, required.capacity)) {
        return update_status(NEXA_UPDATE_INVALID_VALUE);
    }
    std::uint64_t required_length = 0;
    try {
        const auto status = nexa_update_store_copy_aot_handoff_snapshot_v1(
            reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle)),
            static_cast<std::uint64_t>(prepared_token), output.data,
            static_cast<std::uint64_t>(output.capacity), &required_length);
        write_u64_le(required.data, required_length);
        return update_status(status);
    } catch (...) { clear_exception(env); return update_status(NEXA_UPDATE_PANIC); }
}

extern "C" JNIEXPORT void JNICALL
Java_dev_nexa_runtime_portable_NexaPortableUpdateStoreBindings_nativeDestroy(
    JNIEnv *env, jclass, jlong handle) noexcept {
    if (env == nullptr || env->ExceptionCheck()) { clear_exception(env); return; }
    if (handle == 0) return;
    try { nexa_update_store_destroy_v1(
        reinterpret_cast<NexaUpdateStore *>(static_cast<std::uintptr_t>(handle))); }
    catch (...) { clear_exception(env); }
}
