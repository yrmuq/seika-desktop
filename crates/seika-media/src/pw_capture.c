#define _GNU_SOURCE

#include <dlfcn.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/mman.h>
#include <unistd.h>

#include <pipewire/pipewire.h>
#include <spa/param/audio/format-utils.h>
#include <spa/param/buffers.h>
#include <spa/param/video/format-utils.h>
#include <spa/pod/builder.h>

typedef void (*seika_pw_video_cb)(uint32_t width,
                                  uint32_t height,
                                  uint32_t stride,
                                  const uint8_t *bgra,
                                  void *userdata);

typedef void (*seika_pw_audio_cb)(const float *interleaved_f32,
                                  uint32_t frames,
                                  uint32_t channels,
                                  void *userdata);

typedef uint32_t (*seika_pw_playout_cb)(float *interleaved_f32,
                                        uint32_t max_frames,
                                        void *userdata);

typedef void (*seika_pw_app_cb)(uint32_t node_id,
                                const char *serial,
                                uint32_t pid,
                                const char *app_name,
                                const char *binary,
                                const char *media_name,
                                void *userdata);

struct PwApi {
    int ready;
    void *dl;

    void (*pw_init)(int *argc, char **argv[]);
    struct pw_thread_loop *(*pw_thread_loop_new)(const char *name, const struct spa_dict *props);
    void (*pw_thread_loop_destroy)(struct pw_thread_loop *loop);
    struct pw_loop *(*pw_thread_loop_get_loop)(struct pw_thread_loop *loop);
    int (*pw_thread_loop_start)(struct pw_thread_loop *loop);
    void (*pw_thread_loop_stop)(struct pw_thread_loop *loop);
    void (*pw_thread_loop_lock)(struct pw_thread_loop *loop);
    void (*pw_thread_loop_unlock)(struct pw_thread_loop *loop);
    int (*pw_thread_loop_timed_wait)(struct pw_thread_loop *loop, int wait_max_sec);
    void (*pw_thread_loop_signal)(struct pw_thread_loop *loop, bool wait_for_accept);

    struct pw_context *(*pw_context_new)(struct pw_loop *main_loop,
                                         struct pw_properties *props,
                                         size_t user_data_size);
    void (*pw_context_destroy)(struct pw_context *context);
    struct pw_core *(*pw_context_connect)(struct pw_context *context,
                                          struct pw_properties *properties,
                                          size_t user_data_size);
    struct pw_core *(*pw_context_connect_fd)(struct pw_context *context,
                                             int fd,
                                             struct pw_properties *properties,
                                             size_t user_data_size);
    int (*pw_core_disconnect)(struct pw_core *core);

    struct pw_properties *(*pw_properties_new)(const char *key, ...);
    int (*pw_properties_set)(struct pw_properties *properties, const char *key, const char *value);
    void (*pw_properties_free)(struct pw_properties *properties);

    struct pw_stream *(*pw_stream_new)(struct pw_core *core,
                                       const char *name,
                                       struct pw_properties *props);
    void (*pw_stream_destroy)(struct pw_stream *stream);
    void (*pw_stream_add_listener)(struct pw_stream *stream,
                                   struct spa_hook *listener,
                                   const struct pw_stream_events *events,
                                   void *data);
    int (*pw_stream_connect)(struct pw_stream *stream,
                             enum pw_direction direction,
                             uint32_t target_id,
                             enum pw_stream_flags flags,
                             const struct spa_pod **params,
                             uint32_t n_params);
    int (*pw_stream_update_params)(struct pw_stream *stream,
                                   const struct spa_pod **params,
                                   uint32_t n_params);
    struct pw_buffer *(*pw_stream_dequeue_buffer)(struct pw_stream *stream);
    int (*pw_stream_queue_buffer)(struct pw_stream *stream, struct pw_buffer *buffer);
    uint32_t (*pw_stream_get_node_id)(struct pw_stream *stream);

    void (*pw_proxy_destroy)(struct pw_proxy *proxy);
};

static struct PwApi g_pw;
static pthread_once_t g_pw_once = PTHREAD_ONCE_INIT;

#define LOAD_PW_SYM(name)                                     \
    do {                                                      \
        g_pw.name = dlsym(g_pw.dl, #name);                    \
        if (!g_pw.name) {                                     \
            dlclose(g_pw.dl);                                 \
            g_pw.dl = NULL;                                   \
            g_pw.ready = 0;                                   \
            return;                                           \
        }                                                     \
    } while (0)

static void init_pw_api_once(void) {
    g_pw.dl = dlopen("libpipewire-0.3.so.0", RTLD_LAZY | RTLD_LOCAL);
    if (!g_pw.dl) {
        g_pw.ready = 0;
        return;
    }

    LOAD_PW_SYM(pw_init);
    LOAD_PW_SYM(pw_thread_loop_new);
    LOAD_PW_SYM(pw_thread_loop_destroy);
    LOAD_PW_SYM(pw_thread_loop_get_loop);
    LOAD_PW_SYM(pw_thread_loop_start);
    LOAD_PW_SYM(pw_thread_loop_stop);
    LOAD_PW_SYM(pw_thread_loop_lock);
    LOAD_PW_SYM(pw_thread_loop_unlock);
    LOAD_PW_SYM(pw_thread_loop_timed_wait);
    LOAD_PW_SYM(pw_thread_loop_signal);

    LOAD_PW_SYM(pw_context_new);
    LOAD_PW_SYM(pw_context_destroy);
    LOAD_PW_SYM(pw_context_connect);
    LOAD_PW_SYM(pw_context_connect_fd);
    LOAD_PW_SYM(pw_core_disconnect);

    LOAD_PW_SYM(pw_properties_new);
    LOAD_PW_SYM(pw_properties_set);
    LOAD_PW_SYM(pw_properties_free);

    LOAD_PW_SYM(pw_stream_new);
    LOAD_PW_SYM(pw_stream_destroy);
    LOAD_PW_SYM(pw_stream_add_listener);
    LOAD_PW_SYM(pw_stream_connect);
    LOAD_PW_SYM(pw_stream_update_params);
    LOAD_PW_SYM(pw_stream_dequeue_buffer);
    LOAD_PW_SYM(pw_stream_queue_buffer);
    LOAD_PW_SYM(pw_stream_get_node_id);

    LOAD_PW_SYM(pw_proxy_destroy);

    g_pw.pw_init(NULL, NULL);
    g_pw.ready = 1;
}

static int ensure_pw(void) {
    pthread_once(&g_pw_once, init_pw_api_once);
    return g_pw.ready;
}

int seika_pw_available(void) {
    return ensure_pw();
}

/* =========================================================================
 * Video Capture (Wayland XDG Desktop Portal PipeWire remote fd + node_id)
 * ========================================================================= */

typedef struct SeikaPwVideo {
    struct pw_thread_loop *loop;
    struct pw_context *context;
    struct pw_core *core;
    struct pw_registry *registry;
    struct spa_hook registry_listener;
    struct pw_stream *stream;
    struct spa_hook stream_listener;

    uint32_t target_node_id;
    uint32_t width;
    uint32_t height;
    enum spa_video_format video_format;

    uint8_t *bgra_buf;
    size_t bgra_cap;

    pthread_mutex_t title_mu;
    char node_title[256];

    seika_pw_video_cb cb;
    void *userdata;
} SeikaPwVideo;

static void on_video_registry_global(void *data,
                                     uint32_t id,
                                     uint32_t permissions,
                                     const char *type,
                                     uint32_t version,
                                     const struct spa_dict *props) {
    SeikaPwVideo *v = (SeikaPwVideo *)data;
    if (!props || id != v->target_node_id || strcmp(type, PW_TYPE_INTERFACE_Node) != 0) {
        return;
    }
    const char *title = spa_dict_lookup(props, "media.name");
    if (!title || !title[0]) {
        title = spa_dict_lookup(props, "node.description");
    }
    if (!title || !title[0]) {
        title = spa_dict_lookup(props, "application.name");
    }
    if (title && title[0]) {
        pthread_mutex_lock(&v->title_mu);
        snprintf(v->node_title, sizeof(v->node_title), "%s", title);
        pthread_mutex_unlock(&v->title_mu);
    }
}

static const struct pw_registry_events k_video_registry_events = {
    .version = PW_VERSION_REGISTRY_EVENTS,
    .global = on_video_registry_global,
};

static void on_video_param_changed(void *data, uint32_t id, const struct spa_pod *param) {
    SeikaPwVideo *v = (SeikaPwVideo *)data;
    if (!param || id != SPA_PARAM_Format) {
        return;
    }

    struct spa_video_info_raw info;
    memset(&info, 0, sizeof(info));
    if (spa_format_video_raw_parse(param, &info) < 0) {
        return;
    }

    v->width = info.size.width;
    v->height = info.size.height;
    v->video_format = info.format;

    /* Request CPU-mappable buffers (MemFd / MemPtr) so capture works on AMD/NVIDIA/Intel
     * without requiring EGL/Vulkan DMA-BUF import. */
    int32_t stride = (int32_t)(v->width * 4);
    int32_t size = stride * (int32_t)v->height;
    uint8_t pod_buf[512];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(pod_buf, sizeof(pod_buf));
    const struct spa_pod *params[1];
    params[0] = (const struct spa_pod *)spa_pod_builder_add_object(
        &b,
        SPA_TYPE_OBJECT_ParamBuffers,
        SPA_PARAM_Buffers,
        SPA_PARAM_BUFFERS_buffers,
        SPA_POD_CHOICE_RANGE_Int(8, 2, 16),
        SPA_PARAM_BUFFERS_blocks,
        SPA_POD_Int(1),
        SPA_PARAM_BUFFERS_size,
        SPA_POD_Int(size),
        SPA_PARAM_BUFFERS_stride,
        SPA_POD_Int(stride),
        SPA_PARAM_BUFFERS_dataType,
        SPA_POD_CHOICE_FLAGS_Int((1 << SPA_DATA_MemFd) | (1 << SPA_DATA_MemPtr)));
    g_pw.pw_stream_update_params(v->stream, params, 1);
}

static void on_video_process(void *data) {
    SeikaPwVideo *v = (SeikaPwVideo *)data;
    struct pw_buffer *latest = NULL;
    struct pw_buffer *next = NULL;

    /* Always keep the freshest frame and recycle older ones immediately to avoid latency. */
    while ((next = g_pw.pw_stream_dequeue_buffer(v->stream)) != NULL) {
        if (latest != NULL) {
            g_pw.pw_stream_queue_buffer(v->stream, latest);
        }
        latest = next;
    }
    if (!latest) {
        return;
    }

    if (v->width == 0 || v->height == 0 || !latest->buffer || latest->buffer->n_datas == 0) {
        g_pw.pw_stream_queue_buffer(v->stream, latest);
        return;
    }

    struct spa_data *d = &latest->buffer->datas[0];
    if (!d->chunk || d->chunk->size == 0) {
        g_pw.pw_stream_queue_buffer(v->stream, latest);
        return;
    }

    const uint8_t *mapped_base = NULL;
    size_t mapped_len = 0;
    const uint8_t *src = NULL;

    if (d->data != NULL) {
        src = (const uint8_t *)d->data + d->chunk->offset;
    } else if ((d->type == SPA_DATA_MemFd || d->type == SPA_DATA_DmaBuf) && d->fd >= 0) {
        mapped_len = (size_t)d->maxsize + (size_t)d->mapoffset;
        void *m = mmap(NULL, mapped_len, PROT_READ, MAP_SHARED, (int)d->fd, 0);
        if (m != MAP_FAILED) {
            mapped_base = (const uint8_t *)m;
            src = mapped_base + d->mapoffset + d->chunk->offset;
        }
    }

    if (src != NULL) {
        uint32_t w = v->width;
        uint32_t h = v->height;
        uint32_t src_stride = d->chunk->stride > 0 ? (uint32_t)d->chunk->stride : (w * 4);
        uint32_t dst_stride = w * 4;
        size_t avail = d->chunk->size;
        bool enough_rows = (src_stride > 0 && avail >= (size_t)src_stride * (size_t)h);

        if (enough_rows) {
            bool is_bgra_or_bgrx = (v->video_format == SPA_VIDEO_FORMAT_BGRA ||
                                    v->video_format == SPA_VIDEO_FORMAT_BGRx);

            if (is_bgra_or_bgrx) {
                /* Zero-copy fast path: libyuv ARGBToI420 ignores the alpha byte of BGRx,
                 * avoiding a 3+ GB/s memcpy & alpha-fill loop on 4K 120-144 FPS streams. */
                if (v->cb) {
                    v->cb(w, h, src_stride, src, v->userdata);
                }
            } else {
                size_t need = (size_t)dst_stride * (size_t)h;
                if (need > v->bgra_cap) {
                    uint8_t *grown = (uint8_t *)realloc(v->bgra_buf, need);
                    if (grown) {
                        v->bgra_buf = grown;
                        v->bgra_cap = need;
                    }
                }
                if (v->bgra_buf && need <= v->bgra_cap) {
                    bool force_opaque = (v->video_format == SPA_VIDEO_FORMAT_RGBx);
                    for (uint32_t y = 0; y < h; y++) {
                        const uint8_t *srow = src + (size_t)y * src_stride;
                        uint8_t *drow = v->bgra_buf + (size_t)y * dst_stride;
                        for (uint32_t x = 0; x < w; x++) {
                            drow[x * 4 + 0] = srow[x * 4 + 2];
                            drow[x * 4 + 1] = srow[x * 4 + 1];
                            drow[x * 4 + 2] = srow[x * 4 + 0];
                            drow[x * 4 + 3] = force_opaque ? 255 : srow[x * 4 + 3];
                        }
                    }
                    if (v->cb) {
                        v->cb(w, h, dst_stride, v->bgra_buf, v->userdata);
                    }
                }
            }
        }
    }

    if (mapped_base != NULL) {
        munmap((void *)mapped_base, mapped_len);
    }
    g_pw.pw_stream_queue_buffer(v->stream, latest);
}

static const struct pw_stream_events k_video_stream_events = {
    .version = PW_VERSION_STREAM_EVENTS,
    .param_changed = on_video_param_changed,
    .process = on_video_process,
};

SeikaPwVideo *seika_pw_start_video(int pw_fd,
                                   uint32_t node_id,
                                   uint32_t target_fps,
                                   seika_pw_video_cb cb,
                                   void *userdata) {
    if (!ensure_pw() || pw_fd < 0 || !cb) {
        return NULL;
    }

    int dup_fd = dup(pw_fd);
    if (dup_fd < 0) {
        return NULL;
    }

    SeikaPwVideo *v = (SeikaPwVideo *)calloc(1, sizeof(SeikaPwVideo));
    if (!v) {
        close(dup_fd);
        return NULL;
    }
    pthread_mutex_init(&v->title_mu, NULL);
    v->target_node_id = node_id;
    v->cb = cb;
    v->userdata = userdata;

    v->loop = g_pw.pw_thread_loop_new("seika-pw-video", NULL);
    if (!v->loop) {
        close(dup_fd);
        pthread_mutex_destroy(&v->title_mu);
        free(v);
        return NULL;
    }

    if (g_pw.pw_thread_loop_start(v->loop) < 0) {
        close(dup_fd);
        g_pw.pw_thread_loop_destroy(v->loop);
        pthread_mutex_destroy(&v->title_mu);
        free(v);
        return NULL;
    }

    g_pw.pw_thread_loop_lock(v->loop);

    v->context = g_pw.pw_context_new(g_pw.pw_thread_loop_get_loop(v->loop), NULL, 0);
    if (!v->context) {
        close(dup_fd);
        goto fail_locked;
    }

    v->core = g_pw.pw_context_connect_fd(v->context, dup_fd, NULL, 0);
    if (!v->core) {
        close(dup_fd);
        goto fail_locked;
    }
    dup_fd = -1;

    v->registry = pw_core_get_registry(v->core, PW_VERSION_REGISTRY, 0);
    if (v->registry) {
        pw_registry_add_listener(v->registry, &v->registry_listener, &k_video_registry_events, v);
    }

    struct pw_properties *props = g_pw.pw_properties_new(NULL);
    if (!props) {
        goto fail_locked;
    }
    g_pw.pw_properties_set(props, "media.type", "Video");
    g_pw.pw_properties_set(props, "media.category", "Capture");
    g_pw.pw_properties_set(props, "media.role", "Screen");
    g_pw.pw_properties_set(props, "application.name", "Seika");

    v->stream = g_pw.pw_stream_new(v->core, "Seika Screen Capture", props);
    if (!v->stream) {
        goto fail_locked;
    }

    g_pw.pw_stream_add_listener(v->stream, &v->stream_listener, &k_video_stream_events, v);

    uint32_t fps = target_fps > 0 ? target_fps : 60;
    if (fps > 144) {
        fps = 144;
    }

    uint8_t pod_buf[1024];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(pod_buf, sizeof(pod_buf));
    struct spa_rectangle def_size = SPA_RECTANGLE(1920, 1080);
    struct spa_rectangle min_size = SPA_RECTANGLE(1, 1);
    struct spa_rectangle max_size = SPA_RECTANGLE(8192, 4320);
    struct spa_fraction def_fps = SPA_FRACTION(fps, 1);
    struct spa_fraction min_fps = SPA_FRACTION(0, 1);
    struct spa_fraction max_fps = SPA_FRACTION(144, 1);

    const struct spa_pod *params[1];
    params[0] = (const struct spa_pod *)spa_pod_builder_add_object(
        &b,
        SPA_TYPE_OBJECT_Format,
        SPA_PARAM_EnumFormat,
        SPA_FORMAT_mediaType,
        SPA_POD_Id(SPA_MEDIA_TYPE_video),
        SPA_FORMAT_mediaSubtype,
        SPA_POD_Id(SPA_MEDIA_SUBTYPE_raw),
        SPA_FORMAT_VIDEO_format,
        SPA_POD_CHOICE_ENUM_Id(5,
                               SPA_VIDEO_FORMAT_BGRx,
                               SPA_VIDEO_FORMAT_BGRx,
                               SPA_VIDEO_FORMAT_BGRA,
                               SPA_VIDEO_FORMAT_RGBx,
                               SPA_VIDEO_FORMAT_RGBA),
        SPA_FORMAT_VIDEO_size,
        SPA_POD_CHOICE_RANGE_Rectangle(&def_size, &min_size, &max_size),
        SPA_FORMAT_VIDEO_framerate,
        SPA_POD_CHOICE_RANGE_Fraction(&def_fps, &min_fps, &max_fps));

    int rc = g_pw.pw_stream_connect(
        v->stream,
        PW_DIRECTION_INPUT,
        node_id,
        (enum pw_stream_flags)(PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS),
        params,
        1);
    if (rc < 0) {
        goto fail_locked;
    }

    g_pw.pw_thread_loop_unlock(v->loop);
    return v;

fail_locked:
    if (v->stream) {
        g_pw.pw_stream_destroy(v->stream);
    }
    if (v->registry) {
        g_pw.pw_proxy_destroy((struct pw_proxy *)v->registry);
    }
    if (v->core) {
        g_pw.pw_core_disconnect(v->core);
    }
    if (v->context) {
        g_pw.pw_context_destroy(v->context);
    }
    g_pw.pw_thread_loop_unlock(v->loop);
    g_pw.pw_thread_loop_stop(v->loop);
    g_pw.pw_thread_loop_destroy(v->loop);
    pthread_mutex_destroy(&v->title_mu);
    free(v->bgra_buf);
    free(v);
    return NULL;
}

void seika_pw_video_get_title(SeikaPwVideo *v, char *buf, size_t len) {
    if (!v || !buf || len == 0) {
        return;
    }
    pthread_mutex_lock(&v->title_mu);
    snprintf(buf, len, "%s", v->node_title);
    pthread_mutex_unlock(&v->title_mu);
}

void seika_pw_stop_video(SeikaPwVideo *v) {
    if (!v) {
        return;
    }
    g_pw.pw_thread_loop_stop(v->loop);
    if (v->stream) {
        g_pw.pw_stream_destroy(v->stream);
    }
    if (v->registry) {
        g_pw.pw_proxy_destroy((struct pw_proxy *)v->registry);
    }
    if (v->core) {
        g_pw.pw_core_disconnect(v->core);
    }
    if (v->context) {
        g_pw.pw_context_destroy(v->context);
    }
    g_pw.pw_thread_loop_destroy(v->loop);
    pthread_mutex_destroy(&v->title_mu);
    free(v->bgra_buf);
    free(v);
}

/* =========================================================================
 * Audio App Enumeration (PipeWire Stream/Output/Audio nodes)
 * ========================================================================= */

struct PwEnumCtx {
    int devices;
    struct pw_thread_loop *loop;
    int sync_seq;
    int done;
    uint32_t exclude_pid;
    seika_pw_app_cb cb;
    void *userdata;
};

static bool is_seika_node(const struct spa_dict *props, uint32_t exclude_pid) {
    const char *pid_s = spa_dict_lookup(props, "application.process.id");
    if (pid_s && exclude_pid != 0 && (uint32_t)strtoul(pid_s, NULL, 10) == exclude_pid) {
        return true;
    }
    const char *app = spa_dict_lookup(props, "application.name");
    if (app && strcasestr(app, "seika") != NULL) {
        return true;
    }
    const char *bin = spa_dict_lookup(props, "application.process.binary");
    if (bin && strcasestr(bin, "seika") != NULL) {
        return true;
    }
    return false;
}

static void on_enum_core_done(void *data, uint32_t id, int seq) {
    struct PwEnumCtx *ctx = (struct PwEnumCtx *)data;
    if (id == PW_ID_CORE && seq == ctx->sync_seq) {
        ctx->done = 1;
        g_pw.pw_thread_loop_signal(ctx->loop, false);
    }
}

static const struct pw_core_events k_enum_core_events = {
    .version = PW_VERSION_CORE_EVENTS,
    .done = on_enum_core_done,
};

static void on_enum_registry_global(void *data,
                                    uint32_t id,
                                    uint32_t permissions,
                                    const char *type,
                                    uint32_t version,
                                    const struct spa_dict *props) {
    struct PwEnumCtx *ctx = (struct PwEnumCtx *)data;
    if (!props || strcmp(type, PW_TYPE_INTERFACE_Node) != 0) {
        return;
    }
    const char *media_class = spa_dict_lookup(props, "media.class");
    if (ctx->devices) {
        if (media_class && (strncmp(media_class, "Audio/Source", 12) == 0 ||
                            strncmp(media_class, "Audio/Sink", 10) == 0)) {
            const char *name = spa_dict_lookup(props, "node.name");
            const char *desc = spa_dict_lookup(props, "node.description");
            if (name) {
                ctx->cb(id, name, 0, desc ? desc : name, "", media_class, ctx->userdata);
            }
        }
        return;
    }
    if (!media_class || strcmp(media_class, "Stream/Output/Audio") != 0) {
        return;
    }
    if (is_seika_node(props, ctx->exclude_pid)) {
        return;
    }

    const char *serial = spa_dict_lookup(props, "object.serial");
    const char *pid_s = spa_dict_lookup(props, "application.process.id");
    const char *app_name = spa_dict_lookup(props, "application.name");
    const char *binary = spa_dict_lookup(props, "application.process.binary");
    const char *media_name = spa_dict_lookup(props, "media.name");
    uint32_t pid = pid_s ? (uint32_t)strtoul(pid_s, NULL, 10) : 0;

    if (!app_name || !app_name[0]) {
        app_name = (binary && binary[0]) ? binary : (media_name && media_name[0] ? media_name : "App");
    }

    if (ctx->cb) {
        ctx->cb(id,
                serial ? serial : "",
                pid,
                app_name,
                binary ? binary : "",
                media_name ? media_name : "",
                ctx->userdata);
    }
}

static const struct pw_registry_events k_enum_registry_events = {
    .version = PW_VERSION_REGISTRY_EVENTS,
    .global = on_enum_registry_global,
};

int seika_pw_list_audio_apps(uint32_t exclude_pid, int devices, seika_pw_app_cb cb, void *userdata) {
    if (!ensure_pw() || !cb) {
        return -1;
    }

    struct pw_thread_loop *loop = g_pw.pw_thread_loop_new("seika-pw-enum", NULL);
    if (!loop) {
        return -1;
    }
    if (g_pw.pw_thread_loop_start(loop) < 0) {
        g_pw.pw_thread_loop_destroy(loop);
        return -1;
    }

    struct PwEnumCtx ctx;
    memset(&ctx, 0, sizeof(ctx));
    ctx.loop = loop;
    ctx.devices = devices;
    ctx.exclude_pid = exclude_pid;
    ctx.cb = cb;
    ctx.userdata = userdata;

    g_pw.pw_thread_loop_lock(loop);
    struct pw_context *pw_ctx = g_pw.pw_context_new(g_pw.pw_thread_loop_get_loop(loop), NULL, 0);
    struct pw_core *core = pw_ctx ? g_pw.pw_context_connect(pw_ctx, NULL, 0) : NULL;
    struct pw_registry *reg = NULL;
    struct spa_hook core_listener;
    struct spa_hook reg_listener;
    memset(&core_listener, 0, sizeof(core_listener));
    memset(&reg_listener, 0, sizeof(reg_listener));

    int res = -1;
    if (core) {
        pw_core_add_listener(core, &core_listener, &k_enum_core_events, &ctx);
        reg = pw_core_get_registry(core, PW_VERSION_REGISTRY, 0);
        if (reg) {
            pw_registry_add_listener(reg, &reg_listener, &k_enum_registry_events, &ctx);
            ctx.sync_seq = pw_core_sync(core, PW_ID_CORE, 0);
            if (!ctx.done) {
                g_pw.pw_thread_loop_timed_wait(loop, 1);
            }
            res = 0;
        }
    }

    if (reg) {
        spa_hook_remove(&reg_listener);
        g_pw.pw_proxy_destroy((struct pw_proxy *)reg);
    }
    if (core) {
        spa_hook_remove(&core_listener);
        g_pw.pw_core_disconnect(core);
    }
    if (pw_ctx) {
        g_pw.pw_context_destroy(pw_ctx);
    }
    g_pw.pw_thread_loop_unlock(loop);
    g_pw.pw_thread_loop_stop(loop);
    g_pw.pw_thread_loop_destroy(loop);
    return res;
}

/* =========================================================================
 * System / Per-App Audio Capture (PipeWire link-factory capture, echo-free)
 * ========================================================================= */

#define MAX_TRACKED_NODES 128
#define MAX_ACTIVE_LINKS 256

struct TrackedAudioNode {
    bool in_use;
    uint32_t node_id;
    uint32_t out_fl;
    uint32_t out_fr;
    uint32_t out_mono;
    bool linked_fl;
    bool linked_fr;
};

struct ActivePwLink {
    bool in_use;
    uint32_t src_node_id;
    struct pw_proxy *proxy;
};

typedef struct SeikaPwAudio {
    struct pw_thread_loop *loop;
    struct pw_context *context;
    struct pw_core *core;
    struct pw_registry *registry;
    struct spa_hook registry_listener;
    struct pw_stream *stream;
    struct spa_hook stream_listener;

    /* mode == 0: system audio excluding exclude_pid/seika
     * mode == 1: single app matching target_pid / target_serial / target_app_name */
    int mode;
    uint32_t target_pid;
    char target_serial[64];
    char target_app_name[256];
    uint32_t exclude_pid;

    uint32_t our_node_id;
    uint32_t in_fl_port;
    uint32_t in_fr_port;

    struct TrackedAudioNode nodes[MAX_TRACKED_NODES];
    struct ActivePwLink links[MAX_ACTIVE_LINKS];

    seika_pw_audio_cb cb;
    void *userdata;
} SeikaPwAudio;

static bool node_matches_audio_target(const SeikaPwAudio *a, const struct spa_dict *props) {
    const char *media_class = spa_dict_lookup(props, "media.class");
    if (!media_class || strcmp(media_class, "Stream/Output/Audio") != 0) {
        return false;
    }
    if (is_seika_node(props, a->exclude_pid)) {
        return false;
    }
    if (a->mode == 0) {
        return true;
    }

    /* Single-app / single-window mode */
    if (a->target_serial[0]) {
        const char *serial = spa_dict_lookup(props, "object.serial");
        if (serial && strcmp(serial, a->target_serial) == 0) {
            return true;
        }
    }
    if (a->target_pid != 0) {
        const char *pid_s = spa_dict_lookup(props, "application.process.id");
        if (pid_s && (uint32_t)strtoul(pid_s, NULL, 10) == a->target_pid) {
            return true;
        }
    }
    if (a->target_app_name[0]) {
        const char *app = spa_dict_lookup(props, "application.name");
        const char *bin = spa_dict_lookup(props, "application.process.binary");
        const char *media = spa_dict_lookup(props, "media.name");
        if (app && app[0] &&
            (strcasestr(app, a->target_app_name) != NULL ||
             strcasestr(a->target_app_name, app) != NULL)) {
            return true;
        }
        if (bin && bin[0] &&
            (strcasestr(bin, a->target_app_name) != NULL ||
             strcasestr(a->target_app_name, bin) != NULL)) {
            return true;
        }
        if (media && media[0] &&
            (strcasestr(media, a->target_app_name) != NULL ||
             strcasestr(a->target_app_name, media) != NULL)) {
            return true;
        }
    }
    return false;
}

static bool create_pw_link(SeikaPwAudio *a,
                           uint32_t src_node,
                           uint32_t src_port,
                           uint32_t dst_node,
                           uint32_t dst_port) {
    if (!a->core || src_node == 0 || src_port == 0 || dst_node == 0 || dst_port == 0) {
        return false;
    }

    int slot = -1;
    for (int i = 0; i < MAX_ACTIVE_LINKS; i++) {
        if (!a->links[i].in_use) {
            slot = i;
            break;
        }
    }
    if (slot < 0) {
        return false;
    }

    char sn[32], sp[32], dn[32], dp[32];
    snprintf(sn, sizeof(sn), "%u", src_node);
    snprintf(sp, sizeof(sp), "%u", src_port);
    snprintf(dn, sizeof(dn), "%u", dst_node);
    snprintf(dp, sizeof(dp), "%u", dst_port);

    struct pw_properties *props = g_pw.pw_properties_new(NULL);
    if (!props) {
        return false;
    }
    g_pw.pw_properties_set(props, "link.output.node", sn);
    g_pw.pw_properties_set(props, "link.output.port", sp);
    g_pw.pw_properties_set(props, "link.input.node", dn);
    g_pw.pw_properties_set(props, "link.input.port", dp);
    g_pw.pw_properties_set(props, "link.passive", "true");
    g_pw.pw_properties_set(props, "object.linger", "false");

    struct pw_proxy *proxy = (struct pw_proxy *)pw_core_create_object(
        a->core, "link-factory", PW_TYPE_INTERFACE_Link, PW_VERSION_LINK, &props->dict, 0);
    g_pw.pw_properties_free(props);

    if (!proxy) {
        return false;
    }

    a->links[slot].in_use = true;
    a->links[slot].src_node_id = src_node;
    a->links[slot].proxy = proxy;
    return true;
}

static void try_link_all_pending(SeikaPwAudio *a) {
    if (a->our_node_id == 0 || a->our_node_id == PW_ID_ANY) {
        if (a->stream) {
            uint32_t nid = g_pw.pw_stream_get_node_id(a->stream);
            if (nid != PW_ID_ANY && nid != 0) {
                a->our_node_id = nid;
            }
        }
    }
    if (a->our_node_id == 0 || a->our_node_id == PW_ID_ANY) {
        return;
    }
    if (a->in_fl_port == 0 && a->in_fr_port == 0) {
        return;
    }

    for (int i = 0; i < MAX_TRACKED_NODES; i++) {
        struct TrackedAudioNode *n = &a->nodes[i];
        if (!n->in_use) {
            continue;
        }
        uint32_t src_l = n->out_fl ? n->out_fl : n->out_mono;
        uint32_t src_r = n->out_fr ? n->out_fr : (n->out_mono ? n->out_mono : n->out_fl);

        if (!n->linked_fl && src_l != 0 && a->in_fl_port != 0) {
            if (create_pw_link(a, n->node_id, src_l, a->our_node_id, a->in_fl_port)) {
                n->linked_fl = true;
            }
        }
        if (!n->linked_fr && src_r != 0 && a->in_fr_port != 0) {
            if (create_pw_link(a, n->node_id, src_r, a->our_node_id, a->in_fr_port)) {
                n->linked_fr = true;
            }
        }
    }
}

static struct TrackedAudioNode *find_tracked_node(SeikaPwAudio *a, uint32_t node_id) {
    for (int i = 0; i < MAX_TRACKED_NODES; i++) {
        if (a->nodes[i].in_use && a->nodes[i].node_id == node_id) {
            return &a->nodes[i];
        }
    }
    return NULL;
}

static void on_audio_registry_global(void *data,
                                     uint32_t id,
                                     uint32_t permissions,
                                     const char *type,
                                     uint32_t version,
                                     const struct spa_dict *props) {
    SeikaPwAudio *a = (SeikaPwAudio *)data;
    if (!props) {
        return;
    }

    if (strcmp(type, PW_TYPE_INTERFACE_Node) == 0) {
        const char *node_name = spa_dict_lookup(props, "node.name");
        if (node_name && strcmp(node_name, "seika-screen-audio-capture") == 0) {
            const char *pid_s = spa_dict_lookup(props, "application.process.id");
            if (!pid_s || a->exclude_pid == 0 ||
                (uint32_t)strtoul(pid_s, NULL, 10) == a->exclude_pid) {
                a->our_node_id = id;
                try_link_all_pending(a);
                return;
            }
        }

        if (!node_matches_audio_target(a, props)) {
            return;
        }
        if (find_tracked_node(a, id) != NULL) {
            return;
        }
        for (int i = 0; i < MAX_TRACKED_NODES; i++) {
            if (!a->nodes[i].in_use) {
                memset(&a->nodes[i], 0, sizeof(a->nodes[i]));
                a->nodes[i].in_use = true;
                a->nodes[i].node_id = id;
                break;
            }
        }
        return;
    }

    if (strcmp(type, PW_TYPE_INTERFACE_Port) == 0) {
        const char *node_id_s = spa_dict_lookup(props, "node.id");
        const char *dir = spa_dict_lookup(props, "port.direction");
        if (!node_id_s || !dir) {
            return;
        }
        uint32_t nid = (uint32_t)strtoul(node_id_s, NULL, 10);
        const char *chan = spa_dict_lookup(props, "audio.channel");
        const char *port_idx_s = spa_dict_lookup(props, "port.id");
        uint32_t port_idx = port_idx_s ? (uint32_t)strtoul(port_idx_s, NULL, 10) : 99;

        if (a->our_node_id == 0 || a->our_node_id == PW_ID_ANY) {
            uint32_t snid = a->stream ? g_pw.pw_stream_get_node_id(a->stream) : PW_ID_ANY;
            if (snid != PW_ID_ANY && snid != 0) {
                a->our_node_id = snid;
            }
        }

        if (nid == a->our_node_id && strcmp(dir, "in") == 0) {
            if ((chan && strcmp(chan, "FL") == 0) || (!chan && port_idx == 0)) {
                a->in_fl_port = id;
            } else if ((chan && strcmp(chan, "FR") == 0) || (!chan && port_idx == 1)) {
                a->in_fr_port = id;
            }
            try_link_all_pending(a);
            return;
        }

        if (strcmp(dir, "out") == 0) {
            struct TrackedAudioNode *tn = find_tracked_node(a, nid);
            if (!tn) {
                return;
            }
            if ((chan && strcmp(chan, "FL") == 0) || (!chan && port_idx == 0)) {
                tn->out_fl = id;
            } else if ((chan && strcmp(chan, "FR") == 0) || (!chan && port_idx == 1)) {
                tn->out_fr = id;
            } else if (chan && strcmp(chan, "MONO") == 0) {
                tn->out_mono = id;
            }
            try_link_all_pending(a);
        }
    }
}

static void on_audio_registry_global_remove(void *data, uint32_t id) {
    SeikaPwAudio *a = (SeikaPwAudio *)data;
    for (int i = 0; i < MAX_TRACKED_NODES; i++) {
        if (a->nodes[i].in_use && a->nodes[i].node_id == id) {
            a->nodes[i].in_use = false;
        }
    }
    for (int i = 0; i < MAX_ACTIVE_LINKS; i++) {
        if (a->links[i].in_use && a->links[i].src_node_id == id) {
            if (a->links[i].proxy) {
                g_pw.pw_proxy_destroy(a->links[i].proxy);
            }
            a->links[i].in_use = false;
            a->links[i].proxy = NULL;
        }
    }
}

static const struct pw_registry_events k_audio_registry_events = {
    .version = PW_VERSION_REGISTRY_EVENTS,
    .global = on_audio_registry_global,
    .global_remove = on_audio_registry_global_remove,
};

static void on_audio_state_changed(void *data,
                                   enum pw_stream_state old_state,
                                   enum pw_stream_state state,
                                   const char *error) {
    SeikaPwAudio *a = (SeikaPwAudio *)data;
    (void)old_state;
    (void)error;
    if (state >= PW_STREAM_STATE_PAUSED) {
        uint32_t nid = g_pw.pw_stream_get_node_id(a->stream);
        if (nid != PW_ID_ANY && nid != 0) {
            a->our_node_id = nid;
            try_link_all_pending(a);
        }
    }
}

static void on_audio_process(void *data) {
    SeikaPwAudio *a = (SeikaPwAudio *)data;
    struct pw_buffer *b = g_pw.pw_stream_dequeue_buffer(a->stream);
    if (!b) {
        return;
    }

    if (b->buffer && b->buffer->n_datas > 0) {
        struct spa_data *d = &b->buffer->datas[0];
        if (d->data && d->chunk && d->chunk->size >= sizeof(float) * 2) {
            const float *samples = (const float *)((const uint8_t *)d->data + d->chunk->offset);
            uint32_t frames = d->chunk->size / (uint32_t)(sizeof(float) * 2);
            if (frames > 0 && a->cb) {
                a->cb(samples, frames, 2, a->userdata);
            }
        }
    }

    g_pw.pw_stream_queue_buffer(a->stream, b);
}

static const struct pw_stream_events k_audio_stream_events = {
    .version = PW_VERSION_STREAM_EVENTS,
    .state_changed = on_audio_state_changed,
    .process = on_audio_process,
};

SeikaPwAudio *seika_pw_start_audio(int mode,
                                   uint32_t target_pid,
                                   const char *target_serial,
                                   const char *target_app_name,
                                   uint32_t exclude_pid,
                                   seika_pw_audio_cb cb,
                                   void *userdata) {
    if (!ensure_pw() || !cb) {
        return NULL;
    }

    SeikaPwAudio *a = (SeikaPwAudio *)calloc(1, sizeof(SeikaPwAudio));
    if (!a) {
        return NULL;
    }
    a->mode = mode;
    a->target_pid = target_pid;
    a->exclude_pid = exclude_pid;
    a->cb = cb;
    a->userdata = userdata;
    if (target_serial && target_serial[0]) {
        snprintf(a->target_serial, sizeof(a->target_serial), "%s", target_serial);
    }
    if (target_app_name && target_app_name[0]) {
        snprintf(a->target_app_name, sizeof(a->target_app_name), "%s", target_app_name);
    }

    a->loop = g_pw.pw_thread_loop_new("seika-pw-audio", NULL);
    if (!a->loop) {
        free(a);
        return NULL;
    }
    if (g_pw.pw_thread_loop_start(a->loop) < 0) {
        g_pw.pw_thread_loop_destroy(a->loop);
        free(a);
        return NULL;
    }

    g_pw.pw_thread_loop_lock(a->loop);

    a->context = g_pw.pw_context_new(g_pw.pw_thread_loop_get_loop(a->loop), NULL, 0);
    if (!a->context) {
        goto fail_locked;
    }
    a->core = g_pw.pw_context_connect(a->context, NULL, 0);
    if (!a->core) {
        goto fail_locked;
    }

    a->registry = pw_core_get_registry(a->core, PW_VERSION_REGISTRY, 0);
    if (!a->registry) {
        goto fail_locked;
    }
    pw_registry_add_listener(a->registry, &a->registry_listener, &k_audio_registry_events, a);

    struct pw_properties *props = g_pw.pw_properties_new(NULL);
    if (!props) {
        goto fail_locked;
    }
    g_pw.pw_properties_set(props, "media.type", "Audio");
    g_pw.pw_properties_set(props, "media.category", "Capture");
    g_pw.pw_properties_set(props, "media.role", "Screen");
    g_pw.pw_properties_set(props, "application.name", "Seika");
    g_pw.pw_properties_set(props, "node.name", "seika-screen-audio-capture");
    g_pw.pw_properties_set(props, "node.description", "Seika Screen Audio Capture");
    g_pw.pw_properties_set(props, "node.autoconnect", "false");
    g_pw.pw_properties_set(props, "node.passive", "true");

    a->stream = g_pw.pw_stream_new(a->core, "Seika Screen Audio", props);
    if (!a->stream) {
        goto fail_locked;
    }
    g_pw.pw_stream_add_listener(a->stream, &a->stream_listener, &k_audio_stream_events, a);

    uint8_t pod_buf[512];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(pod_buf, sizeof(pod_buf));
    struct spa_audio_info_raw audio_info;
    memset(&audio_info, 0, sizeof(audio_info));
    audio_info.format = SPA_AUDIO_FORMAT_F32;
    audio_info.rate = 48000;
    audio_info.channels = 2;
    audio_info.position[0] = SPA_AUDIO_CHANNEL_FL;
    audio_info.position[1] = SPA_AUDIO_CHANNEL_FR;

    const struct spa_pod *params[1];
    params[0] = spa_format_audio_raw_build(&b, SPA_PARAM_EnumFormat, &audio_info);

    int rc = g_pw.pw_stream_connect(
        a->stream,
        PW_DIRECTION_INPUT,
        PW_ID_ANY,
        (enum pw_stream_flags)(PW_STREAM_FLAG_MAP_BUFFERS | PW_STREAM_FLAG_RT_PROCESS),
        params,
        1);
    if (rc < 0) {
        goto fail_locked;
    }

    g_pw.pw_thread_loop_unlock(a->loop);
    return a;

fail_locked:
    for (int i = 0; i < MAX_ACTIVE_LINKS; i++) {
        if (a->links[i].in_use && a->links[i].proxy) {
            g_pw.pw_proxy_destroy(a->links[i].proxy);
        }
    }
    if (a->stream) {
        g_pw.pw_stream_destroy(a->stream);
    }
    if (a->registry) {
        g_pw.pw_proxy_destroy((struct pw_proxy *)a->registry);
    }
    if (a->core) {
        g_pw.pw_core_disconnect(a->core);
    }
    if (a->context) {
        g_pw.pw_context_destroy(a->context);
    }
    g_pw.pw_thread_loop_unlock(a->loop);
    g_pw.pw_thread_loop_stop(a->loop);
    g_pw.pw_thread_loop_destroy(a->loop);
    free(a);
    return NULL;
}

void seika_pw_stop_audio(SeikaPwAudio *a) {
    if (!a) {
        return;
    }
    g_pw.pw_thread_loop_stop(a->loop);
    for (int i = 0; i < MAX_ACTIVE_LINKS; i++) {
        if (a->links[i].in_use && a->links[i].proxy) {
            g_pw.pw_proxy_destroy(a->links[i].proxy);
            a->links[i].proxy = NULL;
            a->links[i].in_use = false;
        }
    }
    if (a->stream) {
        g_pw.pw_stream_destroy(a->stream);
    }
    if (a->registry) {
        g_pw.pw_proxy_destroy((struct pw_proxy *)a->registry);
    }
    if (a->core) {
        g_pw.pw_core_disconnect(a->core);
    }
    if (a->context) {
        g_pw.pw_context_destroy(a->context);
    }
    g_pw.pw_thread_loop_destroy(a->loop);
    free(a);
}

/* =========================================================================
 * Native PipeWire Microphone Capture (48 kHz Stereo F32, Communication role)
 * ========================================================================= */

typedef struct SeikaPwMic {
    struct pw_thread_loop *loop;
    struct pw_context *context;
    struct pw_core *core;
    struct pw_stream *stream;
    struct spa_hook stream_listener;

    seika_pw_audio_cb cb;
    void *userdata;
} SeikaPwMic;

static void on_mic_process(void *data) {
    SeikaPwMic *m = (SeikaPwMic *)data;
    struct pw_buffer *b = g_pw.pw_stream_dequeue_buffer(m->stream);
    if (!b) {
        return;
    }

    if (b->buffer && b->buffer->n_datas > 0) {
        struct spa_data *d = &b->buffer->datas[0];
        if (d->data && d->chunk && d->chunk->size >= sizeof(float) * 2) {
            const float *samples = (const float *)((const uint8_t *)d->data + d->chunk->offset);
            uint32_t frames = d->chunk->size / (uint32_t)(sizeof(float) * 2);
            if (frames > 0 && m->cb) {
                m->cb(samples, frames, 2, m->userdata);
            }
        }
    }

    g_pw.pw_stream_queue_buffer(m->stream, b);
}

static const struct pw_stream_events k_mic_stream_events = {
    .version = PW_VERSION_STREAM_EVENTS,
    .process = on_mic_process,
};

SeikaPwMic *seika_pw_start_mic(const char *target, seika_pw_audio_cb cb, void *userdata) {
    if (!ensure_pw() || !cb) {
        return NULL;
    }

    SeikaPwMic *m = (SeikaPwMic *)calloc(1, sizeof(SeikaPwMic));
    if (!m) {
        return NULL;
    }
    m->cb = cb;
    m->userdata = userdata;

    m->loop = g_pw.pw_thread_loop_new("seika-pw-mic", NULL);
    if (!m->loop) {
        free(m);
        return NULL;
    }
    if (g_pw.pw_thread_loop_start(m->loop) < 0) {
        g_pw.pw_thread_loop_destroy(m->loop);
        free(m);
        return NULL;
    }

    g_pw.pw_thread_loop_lock(m->loop);

    m->context = g_pw.pw_context_new(g_pw.pw_thread_loop_get_loop(m->loop), NULL, 0);
    if (!m->context) {
        goto fail_locked;
    }
    m->core = g_pw.pw_context_connect(m->context, NULL, 0);
    if (!m->core) {
        goto fail_locked;
    }

    struct pw_properties *props = g_pw.pw_properties_new(NULL);
    if (!props) {
        goto fail_locked;
    }
    g_pw.pw_properties_set(props, "media.type", "Audio");
    g_pw.pw_properties_set(props, "media.category", "Capture");
    g_pw.pw_properties_set(props, "media.role", "Communication");
    g_pw.pw_properties_set(props, "application.name", "Seika");
    if (target && *target) g_pw.pw_properties_set(props, "target.object", target);
    g_pw.pw_properties_set(props, "node.name", "seika-mic");
    g_pw.pw_properties_set(props, "node.description", "Seika Microphone");
    g_pw.pw_properties_set(props, "node.latency", "480/48000");

    m->stream = g_pw.pw_stream_new(m->core, "Seika Microphone", props);
    if (!m->stream) {
        goto fail_locked;
    }
    g_pw.pw_stream_add_listener(m->stream, &m->stream_listener, &k_mic_stream_events, m);

    uint8_t pod_buf[512];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(pod_buf, sizeof(pod_buf));
    struct spa_audio_info_raw audio_info;
    memset(&audio_info, 0, sizeof(audio_info));
    audio_info.format = SPA_AUDIO_FORMAT_F32;
    audio_info.rate = 48000;
    audio_info.channels = 2;
    audio_info.position[0] = SPA_AUDIO_CHANNEL_FL;
    audio_info.position[1] = SPA_AUDIO_CHANNEL_FR;

    const struct spa_pod *params[1];
    params[0] = spa_format_audio_raw_build(&b, SPA_PARAM_EnumFormat, &audio_info);

    int rc = g_pw.pw_stream_connect(
        m->stream,
        PW_DIRECTION_INPUT,
        PW_ID_ANY,
        (enum pw_stream_flags)(PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS |
                               PW_STREAM_FLAG_RT_PROCESS),
        params,
        1);
    if (rc < 0) {
        goto fail_locked;
    }

    g_pw.pw_thread_loop_unlock(m->loop);
    return m;

fail_locked:
    if (m->stream) {
        g_pw.pw_stream_destroy(m->stream);
    }
    if (m->core) {
        g_pw.pw_core_disconnect(m->core);
    }
    if (m->context) {
        g_pw.pw_context_destroy(m->context);
    }
    g_pw.pw_thread_loop_unlock(m->loop);
    g_pw.pw_thread_loop_stop(m->loop);
    g_pw.pw_thread_loop_destroy(m->loop);
    free(m);
    return NULL;
}

void seika_pw_stop_mic(SeikaPwMic *m) {
    if (!m) {
        return;
    }
    g_pw.pw_thread_loop_stop(m->loop);
    if (m->stream) {
        g_pw.pw_stream_destroy(m->stream);
    }
    if (m->core) {
        g_pw.pw_core_disconnect(m->core);
    }
    if (m->context) {
        g_pw.pw_context_destroy(m->context);
    }
    g_pw.pw_thread_loop_destroy(m->loop);
    free(m);
}

/* =========================================================================
 * Native PipeWire Audio Playout (48 kHz Stereo F32, Communication role)
 * ========================================================================= */

typedef struct SeikaPwPlayout {
    struct pw_thread_loop *loop;
    struct pw_context *context;
    struct pw_core *core;
    struct pw_stream *stream;
    struct spa_hook stream_listener;

    seika_pw_playout_cb cb;
    void *userdata;
} SeikaPwPlayout;

static void on_playout_process(void *data) {
    SeikaPwPlayout *p = (SeikaPwPlayout *)data;
    struct pw_buffer *b = g_pw.pw_stream_dequeue_buffer(p->stream);
    if (!b) {
        return;
    }

    if (b->buffer && b->buffer->n_datas > 0) {
        struct spa_data *d = &b->buffer->datas[0];
        if (d->data && d->chunk) {
            uint32_t stride = (uint32_t)(sizeof(float) * 2);
            uint32_t max_frames = d->maxsize / stride;
            uint32_t want = max_frames > 480 ? 480 : max_frames;
            if (b->requested > 0 && b->requested <= (uint64_t)max_frames) {
                want = (uint32_t)b->requested;
            }
            float *dst = (float *)d->data;
            uint32_t written = 0;
            if (want > 0 && p->cb) {
                written = p->cb(dst, want, p->userdata);
                if (written > want) {
                    written = want;
                }
            }
            d->chunk->offset = 0;
            d->chunk->stride = (int32_t)stride;
            d->chunk->size = written * stride;
        }
    }

    g_pw.pw_stream_queue_buffer(p->stream, b);
}

static const struct pw_stream_events k_playout_stream_events = {
    .version = PW_VERSION_STREAM_EVENTS,
    .process = on_playout_process,
};

SeikaPwPlayout *seika_pw_start_playout(const char *target, seika_pw_playout_cb cb, void *userdata) {
    if (!ensure_pw() || !cb) {
        return NULL;
    }

    SeikaPwPlayout *p = (SeikaPwPlayout *)calloc(1, sizeof(SeikaPwPlayout));
    if (!p) {
        return NULL;
    }
    p->cb = cb;
    p->userdata = userdata;

    p->loop = g_pw.pw_thread_loop_new("seika-pw-playout", NULL);
    if (!p->loop) {
        free(p);
        return NULL;
    }
    if (g_pw.pw_thread_loop_start(p->loop) < 0) {
        g_pw.pw_thread_loop_destroy(p->loop);
        free(p);
        return NULL;
    }

    g_pw.pw_thread_loop_lock(p->loop);

    p->context = g_pw.pw_context_new(g_pw.pw_thread_loop_get_loop(p->loop), NULL, 0);
    if (!p->context) {
        goto fail_locked;
    }
    p->core = g_pw.pw_context_connect(p->context, NULL, 0);
    if (!p->core) {
        goto fail_locked;
    }

    struct pw_properties *props = g_pw.pw_properties_new(NULL);
    if (!props) {
        goto fail_locked;
    }
    g_pw.pw_properties_set(props, "media.type", "Audio");
    g_pw.pw_properties_set(props, "media.category", "Playback");
    g_pw.pw_properties_set(props, "media.role", "Communication");
    g_pw.pw_properties_set(props, "application.name", "Seika");
    if (target && *target) g_pw.pw_properties_set(props, "target.object", target);
    g_pw.pw_properties_set(props, "node.name", "seika-playback");
    g_pw.pw_properties_set(props, "node.description", "Seika Call Audio");
    g_pw.pw_properties_set(props, "node.latency", "480/48000");

    p->stream = g_pw.pw_stream_new(p->core, "Seika Call Audio", props);
    if (!p->stream) {
        goto fail_locked;
    }
    g_pw.pw_stream_add_listener(p->stream, &p->stream_listener, &k_playout_stream_events, p);

    uint8_t pod_buf[512];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(pod_buf, sizeof(pod_buf));
    struct spa_audio_info_raw audio_info;
    memset(&audio_info, 0, sizeof(audio_info));
    audio_info.format = SPA_AUDIO_FORMAT_F32;
    audio_info.rate = 48000;
    audio_info.channels = 2;
    audio_info.position[0] = SPA_AUDIO_CHANNEL_FL;
    audio_info.position[1] = SPA_AUDIO_CHANNEL_FR;

    const struct spa_pod *params[1];
    params[0] = spa_format_audio_raw_build(&b, SPA_PARAM_EnumFormat, &audio_info);

    int rc = g_pw.pw_stream_connect(
        p->stream,
        PW_DIRECTION_OUTPUT,
        PW_ID_ANY,
        (enum pw_stream_flags)(PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS |
                               PW_STREAM_FLAG_RT_PROCESS),
        params,
        1);
    if (rc < 0) {
        goto fail_locked;
    }

    g_pw.pw_thread_loop_unlock(p->loop);
    return p;

fail_locked:
    if (p->stream) {
        g_pw.pw_stream_destroy(p->stream);
    }
    if (p->core) {
        g_pw.pw_core_disconnect(p->core);
    }
    if (p->context) {
        g_pw.pw_context_destroy(p->context);
    }
    g_pw.pw_thread_loop_unlock(p->loop);
    g_pw.pw_thread_loop_stop(p->loop);
    g_pw.pw_thread_loop_destroy(p->loop);
    free(p);
    return NULL;
}

void seika_pw_stop_playout(SeikaPwPlayout *p) {
    if (!p) {
        return;
    }
    g_pw.pw_thread_loop_stop(p->loop);
    if (p->stream) {
        g_pw.pw_stream_destroy(p->stream);
    }
    if (p->core) {
        g_pw.pw_core_disconnect(p->core);
    }
    if (p->context) {
        g_pw.pw_context_destroy(p->context);
    }
    g_pw.pw_thread_loop_destroy(p->loop);
    free(p);
}
