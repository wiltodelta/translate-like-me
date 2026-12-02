#ifndef TLM_FFI_H
#define TLM_FFI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef void (*TlmProgressFn)(uintptr_t ctx, double fraction);
typedef void (*TlmCompletionFn)(uintptr_t ctx, const char *result_json);
typedef void (*TlmReleaseCtxFn)(uintptr_t ctx);
typedef void (*TlmCaptureEndedFn)(uintptr_t ctx, bool success);
typedef void (*TlmBridgeStateFn)(uintptr_t ctx, bool connected, bool trusted, const char *version_or_null);
typedef void (*TlmBridgeOptionFn)(uintptr_t ctx, int32_t action_code);
typedef void (*TlmBridgeClientCountFn)(uintptr_t ctx, size_t count);
typedef void (*TlmHotkeyEventFn)(uintptr_t ctx, int32_t kind_code, const char *id_or_null);
typedef int32_t (*TlmQwenStepFn)(uintptr_t ctx, bool has_prev, int32_t prev_tok, bool *out_cancelled, bool *out_failed);

// Frees any NUL-terminated string returned by a `tlm_*` function.
void tlm_string_free(char *ptr);

// Synchronous JSON RPC into `tlm-core` / `tlm-platform`.
// Returns a newly allocated JSON string (`{"ok": ...}` or `{"error": ...}`).
char *tlm_core_call(const char *method, const char *params_json);

// Asynchronous cancellable call. Invokes `done_cb` exactly once with a JSON envelope.
// Returns a non-zero `task_id` that can be passed to `tlm_task_cancel`.
uint64_t tlm_async_call(
    const char *method,
    const char *params_json,
    uintptr_t ctx,
    TlmProgressFn progress_cb,
    TlmCompletionFn done_cb
);

// Signals cancellation for an in-flight `tlm_async_call` or selection/paste task.
void tlm_task_cancel(uint64_t task_id);

// Global hotkey event callback registration (`kind_code`: 0=pairPress, 1=presetPress,
// 2=dictationPress, 3=dictationRelease, 4=dictationCancel).
void tlm_hotkeys_set_callback(uintptr_t ctx, TlmHotkeyEventFn cb);

// Synchronous Qwen greedy token loop with repetition & token-limit detection.
// `out_status`: 0 = ok, 1 = tokenLimit (`*out_limit_count`), 2 = repetition (`*out_limit_count`),
// 3 = cancelled, 4 = callback error.
// On `0`, writes newly allocated array of `int32_t` to `*out_tokens` (length `*out_len`), freed via `tlm_i32_free`.
int32_t tlm_qwen_greedy_decode(
    const int32_t *end_tokens,
    size_t end_tokens_len,
    size_t max_tokens,
    uintptr_t step_ctx,
    TlmQwenStepFn step_fn,
    int32_t **out_tokens,
    size_t *out_len,
    size_t *out_limit_count
);
void tlm_i32_free(int32_t *ptr, size_t len);
void tlm_f32_free(float *ptr, size_t len);

// Binary 16 kHz mono float32 audio pipeline FFI (`0` = ok, `1` = notReady, `2` = microphone,
// `3` = insufficientStorage, `4` = recognitionLimit, `5` = cancelled).
int32_t tlm_audio_load_16k(const char *path, float **out_samples, size_t *out_len);
int32_t tlm_audio_validate_and_normalize(
    const float *samples,
    size_t samples_len,
    float **out_samples,
    size_t *out_len,
    float *out_gain,
    bool *out_silent
);
void tlm_audio_trim_and_pad(
    const float *samples,
    size_t samples_len,
    size_t start,
    size_t end,
    size_t active_samples,
    bool is_qwen,
    float **out_samples,
    size_t *out_len,
    bool *out_is_short
);
void tlm_audio_normalize_gain(
    const float *samples,
    size_t samples_len,
    float **out_samples,
    size_t *out_len,
    float *out_gain
);

// Streaming float32 WAV sink (`DictationAudioFile` in `tlm-core`).
void *tlm_audio_sink_create(const char *path, double sample_rate, uint32_t channels, double max_duration_secs);
int32_t tlm_audio_sink_append(
    void *sink_ptr,
    double sample_rate,
    uint32_t channels,
    const float *const *channel_ptrs,
    size_t frames
);
void tlm_audio_sink_status(void *sink_ptr, double *out_level, bool *out_listening, double *out_trailing_quiet);
int32_t tlm_audio_sink_finish(void *sink_ptr);
void tlm_audio_sink_free(void *sink_ptr);

// Live selection session for Direct edition (`TranslationController`).
void *tlm_selection_begin(uint16_t copy_key, uint16_t paste_key, int32_t *out_pid, char **out_text);
uint64_t tlm_selection_finish_async(
    void *session_ptr,
    const char *replacement_or_null,
    uintptr_t ctx,
    TlmCompletionFn done_cb
);
void tlm_selection_abort(void *session_ptr);

// Real-time AUHAL dictation capture worker and request handles.
void *tlm_capture_worker_create(void *bridge_client_or_null);
void tlm_capture_worker_use_input(void *worker_ptr, const char *uid_or_null);
void tlm_capture_worker_prepare(void *worker_ptr, bool rebuild);
void tlm_capture_worker_release(void *worker_ptr);
void *tlm_capture_worker_start(
    void *worker_ptr,
    uintptr_t ctx,
    TlmCaptureEndedFn ended_cb,
    TlmReleaseCtxFn release_cb
);
void tlm_capture_request_status(
    void *req_ptr,
    double *out_level,
    bool *out_listening,
    double *out_trailing_quiet
);
void tlm_capture_request_end(void *req_ptr);
void tlm_capture_worker_stop_async(
    void *worker_ptr,
    void *req_ptr,
    uintptr_t ctx,
    TlmCompletionFn done_cb
);
void tlm_capture_worker_discard(void *worker_ptr, void *req_ptr);
void tlm_capture_request_free(void *req_ptr);
void tlm_capture_worker_shutdown_and_free(void *worker_ptr);

// MAS Bridge client and Bridge.app server handles.
void *tlm_bridge_client_create(
    const char *socket_path,
    bool same_user_only,
    uintptr_t ctx,
    TlmBridgeStateFn state_cb,
    TlmBridgeOptionFn opt_cb,
    TlmReleaseCtxFn release_cb
);
void tlm_bridge_client_start(void *client_ptr);
void tlm_bridge_client_stop(void *client_ptr);
void tlm_bridge_client_set_option_key(void *client_ptr, bool has_key, int32_t key_code);
void tlm_bridge_client_set_muted(void *client_ptr, bool muted);
char *tlm_bridge_client_snapshot_json(void *client_ptr);
bool tlm_bridge_client_begin_selection(void *client_ptr, char **out_id, char **out_text);
uint64_t tlm_bridge_client_finish_selection_async(
    void *client_ptr,
    const char *id_str,
    const char *replacement_or_null,
    uintptr_t ctx,
    TlmCompletionFn done_cb
);
void tlm_bridge_client_abort_selection(void *client_ptr, const char *id_str);
uint64_t tlm_bridge_client_deliver_dictation_async(
    void *client_ptr,
    const char *text,
    const char *vocab_raw,
    const char *langs_json,
    uintptr_t ctx,
    TlmCompletionFn done_cb
);
void tlm_bridge_client_free(void *client_ptr);

void *tlm_bridge_server_start(
    const char *socket_path,
    bool same_user_only,
    uintptr_t ctx,
    TlmBridgeClientCountFn count_cb,
    TlmReleaseCtxFn release_cb
);
void tlm_bridge_server_broadcast_trust(void *server_ptr, bool trusted);
void tlm_bridge_server_stop_and_free(void *server_ptr);

#ifdef __cplusplus
}
#endif

#endif // TLM_FFI_H
