#ifndef NEXA_RUNTIME_FFI_H
#define NEXA_RUNTIME_FFI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct NexaRuntime NexaRuntime;

typedef enum NexaFfiStatus {
    NEXA_FFI_OK = 0,
    NEXA_FFI_NULL_ARGUMENT = 1,
    NEXA_FFI_INVALID_COUNT = 2,
    NEXA_FFI_INVALID_VALUE = 3,
    NEXA_FFI_STALE_GENERATION = 4,
    NEXA_FFI_LOCK_POISONED = 5,
    NEXA_FFI_PANIC = 255
} NexaFfiStatus;

typedef enum NexaValueTag {
    NEXA_VALUE_NULL = 0,
    NEXA_VALUE_BOOL = 1,
    NEXA_VALUE_I32 = 2,
    NEXA_VALUE_I64 = 3,
    NEXA_VALUE_F32 = 4,
    NEXA_VALUE_F64 = 5,
    NEXA_VALUE_UTF8 = 6,
    NEXA_VALUE_BYTES = 7
} NexaValueTag;

typedef struct NexaByteSlice {
    const uint8_t *data;
    uint32_t length;
} NexaByteSlice;

typedef union NexaValuePayload {
    uint8_t boolean_value;
    int32_t i32_value;
    int64_t i64_value;
    float f32_value;
    double f64_value;
    NexaByteSlice slice;
} NexaValuePayload;

typedef struct NexaBindingUpdate {
    uint64_t node_id;
    uint32_t binding_id;
    uint8_t value_tag;
    uint8_t reserved[3];
    NexaValuePayload value;
} NexaBindingUpdate;

NexaRuntime *nexa_runtime_create_v1(uint64_t initial_generation);
void nexa_runtime_destroy_v1(NexaRuntime *runtime);
NexaFfiStatus nexa_runtime_apply_binding_updates_v1(
    NexaRuntime *runtime,
    const NexaBindingUpdate *updates,
    uint32_t update_count,
    uint64_t program_generation);

#ifdef __cplusplus
}
#endif

#endif
