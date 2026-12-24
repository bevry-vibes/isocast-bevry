#include "whisper.h"
#include "ggml-backend.h"

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct isocast_whisper {
    struct whisper_context *ctx;
};

struct isocast_whisper_segment {
    int64_t t0_ms;
    int64_t t1_ms;
    char *text;
};

void *isocast_whisper_open(const char *path, int use_gpu) {
    ggml_backend_load_all();
    struct whisper_context_params params = whisper_context_default_params();
    params.use_gpu = use_gpu != 0;
    params.flash_attn = true;
    struct whisper_context *ctx = whisper_init_from_file_with_params(path, params);
    if (!ctx) {
        return NULL;
    }
    struct isocast_whisper *handle = calloc(1, sizeof(*handle));
    if (!handle) {
        whisper_free(ctx);
        return NULL;
    }
    handle->ctx = ctx;
    return handle;
}

void isocast_whisper_close(void *raw) {
    if (!raw) {
        return;
    }
    struct isocast_whisper *handle = raw;
    whisper_free(handle->ctx);
    free(handle);
}

int isocast_whisper_transcribe(
    void *raw,
    const float *samples,
    int n_samples,
    const char *language,
    int translate,
    int threads,
    struct isocast_whisper_segment **out_segments,
    int *out_count
) {
    *out_segments = NULL;
    *out_count = 0;
    if (!raw || !samples || n_samples <= 0) {
        return -1;
    }
    struct isocast_whisper *handle = raw;
    struct whisper_full_params params = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    params.n_threads = threads > 0 ? threads : 4;
    params.translate = translate != 0;
    params.language = language && language[0] ? language : NULL;
    params.detect_language = false;
    params.no_context = true;
    params.no_timestamps = false;
    params.single_segment = false;
    params.print_special = false;
    params.print_progress = false;
    params.print_realtime = false;
    params.print_timestamps = false;
    params.suppress_blank = true;
    params.suppress_nst = false;
    params.temperature = 0.0f;
    params.temperature_inc = 0.0f;
    int rc = whisper_full(handle->ctx, params, samples, n_samples);
    if (rc != 0) {
        return rc;
    }
    int count = whisper_full_n_segments(handle->ctx);
    if (count <= 0) {
        return 0;
    }
    struct isocast_whisper_segment *segments = calloc((size_t) count, sizeof(*segments));
    if (!segments) {
        return -2;
    }
    int kept = 0;
    for (int i = 0; i < count; i++) {
        const char *text = whisper_full_get_segment_text(handle->ctx, i);
        if (!text) {
            continue;
        }
        size_t len = strlen(text);
        char *copy = malloc(len + 1);
        if (!copy) {
            continue;
        }
        memcpy(copy, text, len + 1);
        segments[kept].t0_ms = whisper_full_get_segment_t0(handle->ctx, i) * 10;
        segments[kept].t1_ms = whisper_full_get_segment_t1(handle->ctx, i) * 10;
        segments[kept].text = copy;
        kept++;
    }
    *out_segments = segments;
    *out_count = kept;
    return 0;
}

void isocast_whisper_free_segments(struct isocast_whisper_segment *segments, int count) {
    if (!segments) {
        return;
    }
    for (int i = 0; i < count; i++) {
        free(segments[i].text);
    }
    free(segments);
}
