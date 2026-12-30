//! Minimal dynamic ONNX Runtime C API shim. The library is loaded with
//! dlopen at runtime so the app can ship or locate its own native runtime.
#include "onnxruntime_c_api.h"

#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef const OrtApiBase *(ORT_API_CALL *isocast_get_api_base_fn)(void);

struct isocast_ort {
    void *library;
    const OrtApi *api;
    OrtEnv *env;
    OrtSession *session;
    OrtMemoryInfo *memory;
    int threads;
};

static void set_error(char **out, const char *message) {
    if (out) {
        *out = strdup(message ? message : "unknown error");
    }
}

static int check(const OrtApi *api, OrtStatus *status, char **error, const char *what) {
    if (!status) {
        return 1;
    }
    char buffer[2048];
    snprintf(buffer, sizeof(buffer), "%s: %s", what, api ? api->GetErrorMessage(status) : "no API");
    if (api) {
        api->ReleaseStatus(status);
    }
    set_error(error, buffer);
    return 0;
}

void *isocast_ort_open(
    const char *library_path,
    const char *model_path,
    int threads,
    char **error
) {
    if (error) {
        *error = NULL;
    }
    void *library = dlopen(library_path, RTLD_NOW | RTLD_LOCAL);
    if (!library) {
        char buffer[2048];
        snprintf(buffer, sizeof(buffer), "dlopen(%s): %s", library_path, dlerror());
        set_error(error, buffer);
        return NULL;
    }
    isocast_get_api_base_fn get_base =
        (isocast_get_api_base_fn) dlsym(library, "OrtGetApiBase");
    if (!get_base) {
        set_error(error, "OrtGetApiBase symbol not found");
        dlclose(library);
        return NULL;
    }
    const OrtApiBase *base = get_base();
    const OrtApi *api = base->GetApi(ORT_API_VERSION);
    if (!api) {
        set_error(error, "ONNX Runtime C API version mismatch");
        dlclose(library);
        return NULL;
    }
    struct isocast_ort *handle = calloc(1, sizeof(*handle));
    if (!handle) {
        set_error(error, "out of memory");
        dlclose(library);
        return NULL;
    }
    handle->library = library;
    handle->api = api;
    handle->threads = threads > 0 ? threads : 2;
    if (!check(api, api->CreateEnv(ORT_LOGGING_LEVEL_WARNING, "isocast", &handle->env),
               error, "CreateEnv")) {
        goto fail;
    }
    OrtSessionOptions *options = NULL;
    if (!check(api, api->CreateSessionOptions(&options), error, "CreateSessionOptions")) {
        goto fail;
    }
    api->SetIntraOpNumThreads(options, handle->threads);
    api->SetSessionGraphOptimizationLevel(options, ORT_ENABLE_ALL);
    if (!check(api, api->CreateSession(handle->env, model_path, options, &handle->session),
               error, "CreateSession")) {
        api->ReleaseSessionOptions(options);
        goto fail;
    }
    api->ReleaseSessionOptions(options);
    if (!check(api,
               api->CreateCpuMemoryInfo(OrtArenaAllocator, OrtMemTypeDefault, &handle->memory),
               error, "CreateCpuMemoryInfo")) {
        goto fail;
    }
    return handle;

fail:
    if (handle->memory) handle->api->ReleaseMemoryInfo(handle->memory);
    if (handle->session) handle->api->ReleaseSession(handle->session);
    if (handle->env) handle->api->ReleaseEnv(handle->env);
    dlclose(handle->library);
    free(handle);
    return NULL;
}

void isocast_ort_close(void *raw) {
    if (!raw) {
        return;
    }
    struct isocast_ort *handle = raw;
    if (handle->memory) handle->api->ReleaseMemoryInfo(handle->memory);
    if (handle->session) handle->api->ReleaseSession(handle->session);
    if (handle->env) handle->api->ReleaseEnv(handle->env);
    dlclose(handle->library);
    free(handle);
}

// Input types: 0 = float32, 1 = int64.
int isocast_ort_run(
    void *raw,
    int n_inputs,
    const char **names,
    const int *types,
    const int *ranks,
    const int64_t *shapes,
    const void **datas,
    const size_t *byte_lens,
    const char *output_name,
    int *out_type,
    int *out_rank,
    int64_t *out_shape,
    void **out_data,
    size_t *out_bytes,
    char **error
) {
    if (error) {
        *error = NULL;
    }
    if (n_inputs < 1 || n_inputs > 8) {
        set_error(error, "between 1 and 8 inputs are supported");
        return 0;
    }
    struct isocast_ort *handle = raw;
    const OrtApi *api = handle->api;
    OrtValue *values[8] = {0};
    for (int i = 0; i < n_inputs; i++) {
        ONNXTensorElementDataType element_type;
        if (types[i] == 7) {
            element_type = ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64;
        } else if (types[i] == 1) {
            element_type = ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT;
        } else {
            set_error(error, "unsupported input tensor element type");
            for (int j = 0; j < i; j++) api->ReleaseValue(values[j]);
            return 0;
        }
        OrtStatus *status = api->CreateTensorWithDataAsOrtValue(
            handle->memory,
            (void *) datas[i],
            byte_lens[i],
            shapes + i * 8,
            (size_t) ranks[i],
            element_type,
            &values[i]
        );
        if (!check(api, status, error, "CreateTensorWithDataAsOrtValue")) {
            for (int j = 0; j < i; j++) api->ReleaseValue(values[j]);
            return 0;
        }
    }
    OrtValue *output = NULL;
    OrtStatus *status = api->Run(
        handle->session,
        NULL,
        names,
        (const OrtValue *const *) values,
        (size_t) n_inputs,
        &output_name,
        1,
        &output
    );
    for (int i = 0; i < n_inputs; i++) api->ReleaseValue(values[i]);
    if (!check(api, status, error, "Run")) {
        return 0;
    }
    OrtTensorTypeAndShapeInfo *info = NULL;
    if (!check(api, api->GetTensorTypeAndShape(output, &info), error, "GetTensorTypeAndShape")) {
        api->ReleaseValue(output);
        return 0;
    }
    enum ONNXTensorElementDataType element_type;
    size_t rank = 0;
    size_t count = 0;
    size_t bytes = 0;
    const void *data = NULL;
    int ok = check(api, api->GetTensorElementType(info, &element_type), error, "GetTensorElementType")
        && check(api, api->GetDimensionsCount(info, &rank), error, "GetDimensionsCount")
        && rank <= 8
        && check(api, api->GetDimensions(info, out_shape, rank), error, "GetDimensions")
        && check(api, api->GetTensorShapeElementCount(info, &count), error, "GetTensorShapeElementCount")
        && check(api, api->GetTensorData(output, &data), error, "GetTensorData");
    api->ReleaseTensorTypeAndShapeInfo(info);
    if (ok) {
        size_t element_size = 0;
        switch (element_type) {
            case ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT: element_size = 4; break;
            case ONNX_TENSOR_ELEMENT_DATA_TYPE_DOUBLE: element_size = 8; break;
            case ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64: element_size = 8; break;
            case ONNX_TENSOR_ELEMENT_DATA_TYPE_INT32: element_size = 4; break;
            default: element_type = ONNX_TENSOR_ELEMENT_DATA_TYPE_UNDEFINED; break;
        }
        if (element_type == ONNX_TENSOR_ELEMENT_DATA_TYPE_UNDEFINED) {
            set_error(error, "unsupported output tensor element type");
            ok = 0;
        } else {
            bytes = count * element_size;
            *out_type = (int) element_type;
            *out_rank = (int) rank;
            *out_bytes = bytes;
            void *copy = malloc(bytes ? bytes : 1);
            if (!copy) {
                set_error(error, "out of memory");
                ok = 0;
            } else {
                if (bytes) memcpy(copy, data, bytes);
                *out_data = copy;
            }
        }
    }
    api->ReleaseValue(output);
    return ok;
}

// Run a session with several outputs. Input types use the ONNX element type
// codes: 1 = float32, 6 = int32, 7 = int64. Output shapes use a fixed stride
// of 8 int64s per output; output buffers are allocated with malloc and must
// be freed with isocast_ort_free.
int isocast_ort_run_many(
    void *raw,
    int n_inputs,
    const char **names,
    const int *types,
    const int *ranks,
    const int64_t *shapes,
    const void **datas,
    const size_t *byte_lens,
    int n_outputs,
    const char **output_names,
    int *out_types,
    int *out_ranks,
    int64_t *out_shapes,
    void **out_datas,
    size_t *out_bytes,
    char **error
) {
    if (error) *error = NULL;
    if (n_inputs < 1 || n_inputs > 32) {
        set_error(error, "between 1 and 32 inputs are supported");
        return 0;
    }
    if (n_outputs < 1 || n_outputs > 32) {
        set_error(error, "between 1 and 32 outputs are supported");
        return 0;
    }
    struct isocast_ort *handle = raw;
    const OrtApi *api = handle->api;
    OrtValue *values[32] = {0};
    for (int i = 0; i < n_inputs; i++) {
        ONNXTensorElementDataType element_type;
        if (types[i] == 7) {
            element_type = ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64;
        } else if (types[i] == 6) {
            element_type = ONNX_TENSOR_ELEMENT_DATA_TYPE_INT32;
        } else if (types[i] == 1) {
            element_type = ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT;
        } else {
            set_error(error, "unsupported input tensor element type");
            for (int j = 0; j < i; j++) api->ReleaseValue(values[j]);
            return 0;
        }
        OrtStatus *status = api->CreateTensorWithDataAsOrtValue(
            handle->memory,
            (void *) datas[i],
            byte_lens[i],
            shapes + i * 8,
            (size_t) ranks[i],
            element_type,
            &values[i]
        );
        if (!check(api, status, error, "CreateTensorWithDataAsOrtValue")) {
            for (int j = 0; j < i; j++) api->ReleaseValue(values[j]);
            return 0;
        }
    }
    OrtValue *outputs[32] = {0};
    OrtStatus *status = api->Run(
        handle->session,
        NULL,
        names,
        (const OrtValue *const *) values,
        (size_t) n_inputs,
        output_names,
        (size_t) n_outputs,
        outputs
    );
    for (int i = 0; i < n_inputs; i++) api->ReleaseValue(values[i]);
    if (!check(api, status, error, "Run")) {
        return 0;
    }
    int ok = 1;
    for (int i = 0; i < n_outputs && ok; i++) {
        OrtTensorTypeAndShapeInfo *info = NULL;
        if (!check(api, api->GetTensorTypeAndShape(outputs[i], &info), error, "GetTensorTypeAndShape")) {
            ok = 0;
            break;
        }
        enum ONNXTensorElementDataType element_type;
        size_t rank = 0;
        size_t count = 0;
        size_t bytes = 0;
        const void *data = NULL;
        ok = check(api, api->GetTensorElementType(info, &element_type), error, "GetTensorElementType")
            && check(api, api->GetDimensionsCount(info, &rank), error, "GetDimensionsCount")
            && rank <= 8
            && check(api, api->GetDimensions(info, out_shapes + i * 8, rank), error, "GetDimensions")
            && check(api, api->GetTensorShapeElementCount(info, &count), error, "GetTensorShapeElementCount")
            && check(api, api->GetTensorData(outputs[i], &data), error, "GetTensorData");
        api->ReleaseTensorTypeAndShapeInfo(info);
        if (!ok) break;
        size_t element_size = 0;
        switch (element_type) {
            case ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT: element_size = 4; break;
            case ONNX_TENSOR_ELEMENT_DATA_TYPE_DOUBLE: element_size = 8; break;
            case ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64: element_size = 8; break;
            case ONNX_TENSOR_ELEMENT_DATA_TYPE_INT32: element_size = 4; break;
            default: element_type = ONNX_TENSOR_ELEMENT_DATA_TYPE_UNDEFINED; break;
        }
        if (element_type == ONNX_TENSOR_ELEMENT_DATA_TYPE_UNDEFINED) {
            set_error(error, "unsupported output tensor element type");
            ok = 0;
            break;
        }
        bytes = count * element_size;
        void *copy = malloc(bytes ? bytes : 1);
        if (!copy) {
            set_error(error, "out of memory");
            ok = 0;
            break;
        }
        if (bytes) memcpy(copy, data, bytes);
        out_types[i] = (int) element_type;
        out_ranks[i] = (int) rank;
        out_datas[i] = copy;
        out_bytes[i] = bytes;
    }
    for (int i = 0; i < n_outputs; i++) {
        if (outputs[i]) api->ReleaseValue(outputs[i]);
        if (!ok && out_datas[i]) {
            free(out_datas[i]);
            out_datas[i] = NULL;
        }
    }
    return ok;
}

void isocast_ort_free(void *pointer) {
    free(pointer);
}
