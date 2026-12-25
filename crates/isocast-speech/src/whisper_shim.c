#define _GNU_SOURCE
#include "whisper.h"

#include <dlfcn.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef __APPLE__
#include <mach-o/dyld.h>
#else
#include <unistd.h>
#endif

typedef void (*ggml_backend_load_all_fn)(void);
typedef struct whisper_context_params (*whisper_context_default_params_fn)(void);
typedef struct whisper_context *(*whisper_init_from_file_with_params_fn)(
    const char *, struct whisper_context_params);
typedef void (*whisper_free_fn)(struct whisper_context *);
typedef struct whisper_full_params (*whisper_full_default_params_fn)(
    enum whisper_sampling_strategy);
typedef int (*whisper_full_fn)(
    struct whisper_context *, struct whisper_full_params, const float *, int);
typedef int (*whisper_full_n_segments_fn)(struct whisper_context *);
typedef const char *(*whisper_full_get_segment_text_fn)(struct whisper_context *, int);
typedef int64_t (*whisper_full_get_segment_t0_fn)(struct whisper_context *, int);
typedef int64_t (*whisper_full_get_segment_t1_fn)(struct whisper_context *, int);
typedef int (*whisper_full_lang_id_fn)(struct whisper_context *);
typedef const char *(*whisper_lang_str_fn)(int);

struct isocast_whisper {
    struct whisper_context *ctx;
};

struct isocast_whisper_segment {
    int64_t t0_ms;
    int64_t t1_ms;
    char *text;
};

static struct {
    int ok;
    void *whisper_library;
    void *ggml_library;
    ggml_backend_load_all_fn ggml_load_all;
    whisper_context_default_params_fn context_default_params;
    whisper_init_from_file_with_params_fn init_from_file;
    whisper_free_fn free_ctx;
    whisper_full_default_params_fn full_default_params;
    whisper_full_fn full;
    whisper_full_n_segments_fn full_n_segments;
    whisper_full_get_segment_text_fn full_get_segment_text;
    whisper_full_get_segment_t0_fn full_get_segment_t0;
    whisper_full_get_segment_t1_fn full_get_segment_t1;
    whisper_full_lang_id_fn full_lang_id;
    whisper_lang_str_fn lang_str;
} api;

static pthread_once_t api_once = PTHREAD_ONCE_INIT;

static int file_exists(const char *path) {
    FILE *file = fopen(path, "rb");
    if (!file) {
        return 0;
    }
    fclose(file);
    return 1;
}

static void *try_load_path(const char *path) {
    if (!path || !path[0] || !file_exists(path)) {
        return NULL;
    }
    return dlopen(path, RTLD_NOW | RTLD_LOCAL);
}

static int executable_dir(char *out, size_t size) {
#ifdef __APPLE__
    uint32_t needed = (uint32_t) size;
    if (_NSGetExecutablePath(out, &needed) != 0 || needed > size) {
        return 0;
    }
#else
    ssize_t len = readlink("/proc/self/exe", out, size - 1);
    if (len <= 0) {
        return 0;
    }
    out[len] = '\0';
#endif
    char *slash = strrchr(out, '/');
    if (!slash) {
        return 0;
    }
    *slash = '\0';
    return 1;
}

static void *load_named(const char *explicit_path, const char *env_dir,
                        const char *const *dirs, size_t dir_count,
                        const char *const *names, size_t name_count) {
    void *handle = try_load_path(explicit_path);
    if (handle) {
        return handle;
    }
    char path[4096];
    if (env_dir && env_dir[0]) {
        for (size_t i = 0; i < name_count; i++) {
            snprintf(path, sizeof(path), "%s/%s", env_dir, names[i]);
            handle = try_load_path(path);
            if (handle) {
                return handle;
            }
        }
    }
    for (size_t d = 0; d < dir_count; d++) {
        for (size_t i = 0; i < name_count; i++) {
            snprintf(path, sizeof(path), "%s/%s", dirs[d], names[i]);
            handle = try_load_path(path);
            if (handle) {
                return handle;
            }
        }
    }
    for (size_t i = 0; i < name_count; i++) {
        handle = try_load_path(names[i]);
        if (handle) {
            return handle;
        }
    }
    return NULL;
}

static void load_api(void) {
    char exe[2048];
    char near[4096];
    char dirs[6][4096];
    const char *dir_ptrs[12];
    size_t dir_count = 0;
    if (executable_dir(exe, sizeof(exe))) {
        snprintf(near, sizeof(near), "%s/../Frameworks", exe);
        strcpy(dirs[dir_count++], near);
        snprintf(near, sizeof(near), "%s/Frameworks", exe);
        strcpy(dirs[dir_count++], near);
        snprintf(near, sizeof(near), "%s/../lib", exe);
        strcpy(dirs[dir_count++], near);
        strcpy(dirs[dir_count++], exe);
    }
    for (size_t i = 0; i < dir_count; i++) {
        dir_ptrs[i] = dirs[i];
    }
    static const char *const extra_dirs[] = {
        "/opt/homebrew/opt/whisper.cpp/lib",
        "/opt/homebrew/lib",
        "/usr/local/lib",
        "/usr/lib",
        "/usr/lib/aarch64-linux-gnu",
        "/usr/lib/x86_64-linux-gnu",
    };
    // Add the standard directories after the executable-relative ones.
    for (size_t i = 0; i < sizeof(extra_dirs) / sizeof(extra_dirs[0]) && dir_count < 12; i++) {
        dir_ptrs[dir_count++] = extra_dirs[i];
    }
    static const char *const names[] = {
        "libwhisper.dylib",
        "libwhisper.1.dylib",
        "libwhisper.so",
        "libwhisper.so.1",
    };
    const char *explicit_path = getenv("ISOCAST_WHISPER_LIB");
    const char *env_dir = getenv("ISOCAST_WHISPER_LIB_DIR");
    void *lib = load_named(explicit_path, env_dir, dir_ptrs, dir_count,
                           names, sizeof(names) / sizeof(names[0]));
    if (!lib) {
        return;
    }
    api.whisper_library = lib;

    static const char *const ggml_names[] = {
        "libggml.dylib",
        "libggml.1.dylib",
        "libggml.so",
        "libggml.so.1",
    };
    void *ggml = load_named(NULL, env_dir, dir_ptrs, dir_count,
                            ggml_names, sizeof(ggml_names) / sizeof(ggml_names[0]));
    if (ggml) {
        api.ggml_library = ggml;
        api.ggml_load_all = (ggml_backend_load_all_fn) dlsym(ggml, "ggml_backend_load_all");
    }
    if (!api.ggml_load_all) {
        api.ggml_load_all = (ggml_backend_load_all_fn) dlsym(lib, "ggml_backend_load_all");
    }

    api.context_default_params =
        (whisper_context_default_params_fn) dlsym(lib, "whisper_context_default_params");
    api.init_from_file =
        (whisper_init_from_file_with_params_fn) dlsym(lib, "whisper_init_from_file_with_params");
    api.free_ctx = (whisper_free_fn) dlsym(lib, "whisper_free");
    api.full_default_params =
        (whisper_full_default_params_fn) dlsym(lib, "whisper_full_default_params");
    api.full = (whisper_full_fn) dlsym(lib, "whisper_full");
    api.full_n_segments =
        (whisper_full_n_segments_fn) dlsym(lib, "whisper_full_n_segments");
    api.full_get_segment_text =
        (whisper_full_get_segment_text_fn) dlsym(lib, "whisper_full_get_segment_text");
    api.full_get_segment_t0 =
        (whisper_full_get_segment_t0_fn) dlsym(lib, "whisper_full_get_segment_t0");
    api.full_get_segment_t1 =
        (whisper_full_get_segment_t1_fn) dlsym(lib, "whisper_full_get_segment_t1");
    api.full_lang_id = (whisper_full_lang_id_fn) dlsym(lib, "whisper_full_lang_id");
    api.lang_str = (whisper_lang_str_fn) dlsym(lib, "whisper_lang_str");
    api.ok = api.context_default_params && api.init_from_file && api.free_ctx
        && api.full_default_params && api.full && api.full_n_segments
        && api.full_get_segment_text && api.full_get_segment_t0 && api.full_get_segment_t1;
}

void *isocast_whisper_open(const char *path, int use_gpu) {
    pthread_once(&api_once, load_api);
    if (!api.ok) {
        return NULL;
    }
    if (api.ggml_load_all) {
        api.ggml_load_all();
    }
    struct whisper_context_params params = api.context_default_params();
    params.use_gpu = use_gpu != 0;
    params.flash_attn = true;
    struct whisper_context *ctx = api.init_from_file(path, params);
    if (!ctx) {
        return NULL;
    }
    struct isocast_whisper *handle = calloc(1, sizeof(*handle));
    if (!handle) {
        api.free_ctx(ctx);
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
    if (api.ok) {
        api.free_ctx(handle->ctx);
    }
    free(handle);
}

int isocast_whisper_transcribe(
    void *raw,
    const float *samples,
    int n_samples,
    const char *language,
    int translate,
    int threads,
    int audio_ctx,
    int low_latency,
    struct isocast_whisper_segment **out_segments,
    int *out_count,
    char *out_language,
    int out_language_size
) {
    *out_segments = NULL;
    *out_count = 0;
    if (out_language && out_language_size > 0) {
        out_language[0] = '\0';
    }
    if (!api.ok || !raw || !samples || n_samples <= 0) {
        return -1;
    }
    struct isocast_whisper *handle = raw;
    struct whisper_full_params params = api.full_default_params(WHISPER_SAMPLING_GREEDY);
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
    if (audio_ctx > 0) {
        params.audio_ctx = audio_ctx;
    }
    if (low_latency) {
        params.no_timestamps = true;
        params.single_segment = true;
        params.greedy.best_of = 1;
    }
    int rc = api.full(handle->ctx, params, samples, n_samples);
    if (rc != 0) {
        return rc;
    }
    if (out_language && out_language_size > 0 && api.full_lang_id && api.lang_str) {
        const char *code = api.lang_str(api.full_lang_id(handle->ctx));
        if (code && code[0]) {
            snprintf(out_language, (size_t) out_language_size, "%s", code);
        }
    }
    int count = api.full_n_segments(handle->ctx);
    if (count <= 0) {
        return 0;
    }
    struct isocast_whisper_segment *segments = calloc((size_t) count, sizeof(*segments));
    if (!segments) {
        return -2;
    }
    int kept = 0;
    for (int i = 0; i < count; i++) {
        const char *text = api.full_get_segment_text(handle->ctx, i);
        if (!text) {
            continue;
        }
        size_t len = strlen(text);
        char *copy = malloc(len + 1);
        if (!copy) {
            continue;
        }
        memcpy(copy, text, len + 1);
        segments[kept].t0_ms = api.full_get_segment_t0(handle->ctx, i) * 10;
        segments[kept].t1_ms = api.full_get_segment_t1(handle->ctx, i) * 10;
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
