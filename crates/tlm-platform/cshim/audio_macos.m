#import <AVFoundation/AVFoundation.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreAudio/CoreAudio.h>
#import <Foundation/Foundation.h>
#include <math.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static char *tlm_audio_dup(NSString *s) {
    if (!s) return NULL;
    const char *u = [s UTF8String];
    return u ? strdup(u) : NULL;
}

int32_t tlm_mic_auth_status(void) {
    return (int32_t)[AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
}

bool tlm_mic_request_access_blocking(void) {
    @autoreleasepool {
        AVAuthorizationStatus st = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
        if (st == AVAuthorizationStatusAuthorized) return true;
        if (st != AVAuthorizationStatusNotDetermined) return false;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block bool granted = false;
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL ok) {
            granted = ok;
            dispatch_semaphore_signal(sem);
        }];
        dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);
        return granted;
    }
}

static AudioObjectPropertyAddress tlm_addr(AudioObjectPropertySelector sel, AudioObjectPropertyScope scope) {
    AudioObjectPropertyAddress a = {sel, scope, kAudioObjectPropertyElementMain};
    return a;
}

static bool tlm_u32_prop(AudioObjectID dev, AudioObjectPropertySelector sel, AudioObjectPropertyScope scope, uint32_t *outVal) {
    AudioObjectPropertyAddress a = tlm_addr(sel, scope);
    if (!AudioObjectHasProperty(dev, &a)) return false;
    UInt32 size = sizeof(uint32_t);
    uint32_t v = 0;
    if (AudioObjectGetPropertyData(dev, &a, 0, NULL, &size, &v) != noErr || size != sizeof(uint32_t)) return false;
    *outVal = v;
    return true;
}

uint32_t tlm_default_audio_device(bool is_input) {
    AudioObjectPropertySelector sel = is_input ? kAudioHardwarePropertyDefaultInputDevice : kAudioHardwarePropertyDefaultOutputDevice;
    uint32_t dev = kAudioObjectUnknown;
    if (!tlm_u32_prop(kAudioObjectSystemObject, sel, kAudioObjectPropertyScopeGlobal, &dev)) return 0;
    return dev == kAudioObjectUnknown ? 0 : dev;
}

size_t tlm_visible_audio_devices(uint32_t *out_ids, size_t max_len) {
    AudioObjectPropertyAddress a = tlm_addr(kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal);
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &a, 0, NULL, &size) != noErr || size == 0) return 0;
    size_t count = size / sizeof(AudioDeviceID);
    AudioDeviceID *buf = (AudioDeviceID *)calloc(count, sizeof(AudioDeviceID));
    if (!buf) return 0;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, &size, buf) != noErr) {
        free(buf);
        return 0;
    }
    size_t actual = size / sizeof(AudioDeviceID);
    if (actual > count) actual = count;
    size_t written = 0;
    for (size_t i = 0; i < actual && written < max_len; i++) {
        AudioDeviceID dev = buf[i];
        if (dev == kAudioObjectUnknown) continue;
        uint32_t hidden = 0;
        if (tlm_u32_prop(dev, kAudioDevicePropertyIsHidden, kAudioObjectPropertyScopeGlobal, &hidden) && hidden == 1) {
            continue;
        }
        out_ids[written++] = dev;
    }
    free(buf);
    return written;
}

static char *tlm_device_cfstring(AudioObjectID dev, AudioObjectPropertySelector sel) {
    AudioObjectPropertyAddress a = tlm_addr(sel, kAudioObjectPropertyScopeGlobal);
    CFStringRef str = NULL;
    UInt32 size = sizeof(CFStringRef);
    if (AudioObjectGetPropertyData(dev, &a, 0, NULL, &size, &str) != noErr || !str) return NULL;
    NSString *ns = CFBridgingRelease(str);
    return tlm_audio_dup(ns);
}

char *tlm_audio_device_name(uint32_t dev) {
    return tlm_device_cfstring(dev, kAudioObjectPropertyName);
}

char *tlm_audio_device_uid(uint32_t dev) {
    return tlm_device_cfstring(dev, kAudioDevicePropertyDeviceUID);
}

uint32_t tlm_audio_device_by_uid(const char *uid_str) {
    if (!uid_str) return 0;
    @autoreleasepool {
        NSString *ns = [NSString stringWithUTF8String:uid_str];
        if (!ns) return 0;
        CFStringRef cf = (__bridge CFStringRef)ns;
        AudioObjectPropertyAddress a = tlm_addr(kAudioHardwarePropertyTranslateUIDToDevice, kAudioObjectPropertyScopeGlobal);
        AudioDeviceID dev = kAudioObjectUnknown;
        UInt32 size = sizeof(AudioDeviceID);
        OSStatus st = AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, sizeof(CFStringRef), &cf, &size, &dev);
        return (st == noErr && dev != kAudioObjectUnknown) ? dev : 0;
    }
}

uint32_t tlm_audio_device_transport_raw(uint32_t dev) {
    uint32_t raw = 0;
    return tlm_u32_prop(dev, kAudioDevicePropertyTransportType, kAudioObjectPropertyScopeGlobal, &raw) ? raw : 0;
}

bool tlm_audio_device_is_alive(uint32_t dev) {
    uint32_t alive = 0;
    return tlm_u32_prop(dev, kAudioDevicePropertyDeviceIsAlive, kAudioObjectPropertyScopeGlobal, &alive) && alive == 1;
}

double tlm_audio_device_nominal_rate(uint32_t dev) {
    AudioObjectPropertyAddress a = tlm_addr(kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal);
    if (!AudioObjectHasProperty(dev, &a)) return 0.0;
    Float64 rate = 0.0;
    UInt32 size = sizeof(Float64);
    if (AudioObjectGetPropertyData(dev, &a, 0, NULL, &size, &rate) != noErr || size != sizeof(Float64)) return 0.0;
    return isfinite(rate) && rate > 0 ? rate : 0.0;
}

bool tlm_audio_device_data_source(uint32_t dev, uint32_t *out_src) {
    return tlm_u32_prop(dev, kAudioDevicePropertyDataSource, kAudioObjectPropertyScopeInput, out_src);
}

uint32_t tlm_audio_device_input_channels(uint32_t dev) {
    AudioObjectPropertyAddress a = tlm_addr(kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeInput);
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(dev, &a, 0, NULL, &size) != noErr || size < sizeof(AudioBufferList)) return 0;
    AudioBufferList *list = (AudioBufferList *)calloc(1, size);
    if (!list) return 0;
    UInt32 readSize = size;
    if (AudioObjectGetPropertyData(dev, &a, 0, NULL, &readSize, list) != noErr || readSize < sizeof(AudioBufferList) || readSize > size) {
        free(list);
        return 0;
    }
    size_t maxBufs = 1 + (readSize - sizeof(AudioBufferList)) / sizeof(AudioBuffer);
    if (list->mNumberBuffers > maxBufs) {
        free(list);
        return 0;
    }
    uint32_t total = 0;
    for (UInt32 i = 0; i < list->mNumberBuffers; i++) {
        total += list->mBuffers[i].mNumberChannels;
    }
    free(list);
    return total;
}

int32_t tlm_audio_output_is_muted(uint32_t dev) {
    uint32_t val = 0;
    if (!tlm_u32_prop(dev, kAudioDevicePropertyMute, kAudioObjectPropertyScopeOutput, &val)) return -1;
    return val != 0 ? 1 : 0;
}

bool tlm_audio_output_set_muted(uint32_t dev, bool muted) {
    AudioObjectPropertyAddress a = tlm_addr(kAudioDevicePropertyMute, kAudioObjectPropertyScopeOutput);
    Boolean settable = false;
    if (AudioObjectIsPropertySettable(dev, &a, &settable) != noErr || !settable) return false;
    UInt32 val = muted ? 1 : 0;
    return AudioObjectSetPropertyData(dev, &a, 0, NULL, sizeof(UInt32), &val) == noErr;
}

static bool tlm_audio_input_volume_addr(uint32_t dev, AudioObjectPropertyAddress *out_addr) {
    UInt32 elems[2] = {kAudioObjectPropertyElementMain, 1};
    for (int i = 0; i < 2; i++) {
        AudioObjectPropertyAddress a = {
            kAudioDevicePropertyVolumeScalar,
            kAudioObjectPropertyScopeInput,
            elems[i],
        };
        if (AudioObjectHasProperty(dev, &a)) {
            *out_addr = a;
            return true;
        }
    }
    return false;
}

float tlm_audio_input_volume(uint32_t dev) {
    AudioObjectPropertyAddress a;
    if (!tlm_audio_input_volume_addr(dev, &a)) return -1.0f;
    Float32 vol = -1.0f;
    UInt32 size = sizeof(Float32);
    if (AudioObjectGetPropertyData(dev, &a, 0, NULL, &size, &vol) != noErr ||
        size != sizeof(Float32) || !isfinite(vol)) {
        return -1.0f;
    }
    return vol;
}

bool tlm_audio_input_set_volume(uint32_t dev, float volume) {
    if (!isfinite(volume)) return false;
    AudioObjectPropertyAddress a;
    if (!tlm_audio_input_volume_addr(dev, &a)) return false;
    Boolean settable = false;
    if (AudioObjectIsPropertySettable(dev, &a, &settable) != noErr || !settable) return false;
    Float32 clamped = volume < 0.0f ? 0.0f : (volume > 1.0f ? 1.0f : volume);
    return AudioObjectSetPropertyData(dev, &a, 0, NULL, sizeof(Float32), &clamped) == noErr;
}

// --- Core Audio Property Observer ---
typedef void (*TlmAudioChangedFn)(uintptr_t ctx);

typedef struct {
    AudioObjectID device;
    AudioObjectPropertyAddress address;
} TlmAudioReg;

@interface TlmAudioObserver : NSObject {
@public
    _Atomic bool _stopped;
    TlmAudioReg _sysRegs[2];
    size_t _sysCount;
    TlmAudioReg _devRegs[4];
    size_t _devCount;
}
@property (nonatomic, strong) dispatch_queue_t queue;
@property (nonatomic, copy) AudioObjectPropertyListenerBlock block;
@end

@implementation TlmAudioObserver
- (void)clearDevRegs {
    for (size_t i = 0; i < _devCount; i++) {
        AudioObjectRemovePropertyListenerBlock(_devRegs[i].device, &_devRegs[i].address, self.queue, self.block);
    }
    _devCount = 0;
}
- (void)stopAll {
    atomic_store(&_stopped, true);
    [self clearDevRegs];
    for (size_t i = 0; i < _sysCount; i++) {
        AudioObjectRemovePropertyListenerBlock(_sysRegs[i].device, &_sysRegs[i].address, self.queue, self.block);
    }
    _sysCount = 0;
    if (self.queue) {
        dispatch_sync(self.queue, ^{});
    }
}
@end

void *tlm_audio_observer_create(uintptr_t ctx, TlmAudioChangedFn cb) {
    TlmAudioObserver *obs = [[TlmAudioObserver alloc] init];
    atomic_init(&obs->_stopped, false);
    obs.queue = dispatch_queue_create("com.wiltodelta.translatelikeme.input-events", DISPATCH_QUEUE_SERIAL);
    __weak TlmAudioObserver *weakObs = obs;
    obs.block = ^(UInt32 count, const AudioObjectPropertyAddress *addrs) {
        (void)count;
        (void)addrs;
        TlmAudioObserver *strongObs = weakObs;
        if (!strongObs || atomic_load(&strongObs->_stopped)) {
            return;
        }
        if (cb) cb(ctx);
    };
    AudioObjectPropertySelector sels[2] = {kAudioHardwarePropertyDevices, kAudioHardwarePropertyDefaultInputDevice};
    for (int i = 0; i < 2; i++) {
        AudioObjectPropertyAddress a = tlm_addr(sels[i], kAudioObjectPropertyScopeGlobal);
        if (AudioObjectAddPropertyListenerBlock(kAudioObjectSystemObject, &a, obs.queue, obs.block) == noErr) {
            obs->_sysRegs[obs->_sysCount++] = (TlmAudioReg){kAudioObjectSystemObject, a};
        }
    }
    return (__bridge_retained void *)obs;
}

void tlm_audio_observer_watch_device(void *ptr, uint32_t dev) {
    if (!ptr) return;
    TlmAudioObserver *obs = (__bridge TlmAudioObserver *)ptr;
    [obs clearDevRegs];
    if (dev == 0) return;
    AudioObjectPropertySelector globals[2] = {kAudioDevicePropertyDeviceIsAlive, kAudioDevicePropertyNominalSampleRate};
    for (int i = 0; i < 2; i++) {
        AudioObjectPropertyAddress a = tlm_addr(globals[i], kAudioObjectPropertyScopeGlobal);
        if (AudioObjectAddPropertyListenerBlock(dev, &a, obs.queue, obs.block) == noErr) {
            obs->_devRegs[obs->_devCount++] = (TlmAudioReg){dev, a};
        }
    }
    AudioObjectPropertySelector inputs[2] = {kAudioDevicePropertyStreamConfiguration, kAudioDevicePropertyDataSource};
    for (int i = 0; i < 2; i++) {
        AudioObjectPropertyAddress a = tlm_addr(inputs[i], kAudioObjectPropertyScopeInput);
        if (AudioObjectHasProperty(dev, &a) &&
            AudioObjectAddPropertyListenerBlock(dev, &a, obs.queue, obs.block) == noErr) {
            obs->_devRegs[obs->_devCount++] = (TlmAudioReg){dev, a};
        }
    }
}

void tlm_audio_observer_free(void *ptr) {
    if (!ptr) return;
    TlmAudioObserver *obs = (__bridge_transfer TlmAudioObserver *)ptr;
    [obs stopAll];
}

// --- Input-Only AUHAL (TN2091) ---
typedef void (*TlmAuhalRenderFn)(
    uintptr_t ctx,
    bool sample_time_valid,
    double sample_time,
    uint32_t frames,
    uint32_t channels,
    const float *const *channel_ptrs
);

typedef struct TlmAuhalState {
    AudioUnit unit;
    double configured_rate;
    uint32_t configured_channels;
    uint32_t max_frames;
    float *samples;
    const float **channel_ptrs;
    AudioBufferList *buffer_list;
    _Atomic bool wants_running;
    bool initialized;
    uintptr_t cb_ctx;
    TlmAuhalRenderFn render_cb;
    TlmAudioChangedFn changed_cb;
} TlmAuhalState;

static bool tlm_auhal_hw_shape(AudioUnit unit, double *out_rate, uint32_t *out_channels) {
    AudioStreamBasicDescription desc;
    memset(&desc, 0, sizeof(desc));
    UInt32 size = sizeof(desc);
    if (AudioUnitGetProperty(unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, 1, &desc, &size) != noErr) {
        return false;
    }
    if (!isfinite(desc.mSampleRate) || desc.mSampleRate <= 0 || desc.mChannelsPerFrame == 0) return false;
    *out_rate = desc.mSampleRate;
    *out_channels = desc.mChannelsPerFrame;
    return true;
}

static bool tlm_auhal_query_running(AudioUnit unit) {
    UInt32 running = 0;
    UInt32 size = sizeof(UInt32);
    if (AudioUnitGetProperty(unit, kAudioOutputUnitProperty_IsRunning, kAudioUnitScope_Global, 0, &running, &size) != noErr) {
        return false;
    }
    return running != 0;
}

static OSStatus tlm_auhal_input_callback(
    void *inRefCon,
    AudioUnitRenderActionFlags *ioActionFlags,
    const AudioTimeStamp *inTimeStamp,
    UInt32 inBusNumber,
    UInt32 inNumberFrames,
    AudioBufferList *ioData
) {
    (void)ioData;
    TlmAuhalState *st = (TlmAuhalState *)inRefCon;
    if (inNumberFrames == 0 || inNumberFrames > st->max_frames) {
        return kAudioUnitErr_TooManyFramesToProcess;
    }
    UInt32 byteSize = inNumberFrames * sizeof(float);
    st->buffer_list->mNumberBuffers = st->configured_channels;
    for (uint32_t ch = 0; ch < st->configured_channels; ch++) {
        float *ptr = st->samples + (size_t)ch * (size_t)st->max_frames;
        st->buffer_list->mBuffers[ch].mNumberChannels = 1;
        st->buffer_list->mBuffers[ch].mDataByteSize = byteSize;
        st->buffer_list->mBuffers[ch].mData = ptr;
        st->channel_ptrs[ch] = ptr;
    }
    OSStatus status = AudioUnitRender(st->unit, ioActionFlags, inTimeStamp, inBusNumber, inNumberFrames, st->buffer_list);
    if (status != noErr) return status;
    if (st->render_cb) {
        bool valid = inTimeStamp && (inTimeStamp->mFlags & kAudioTimeStampSampleTimeValid) && isfinite(inTimeStamp->mSampleTime);
        double stime = valid ? inTimeStamp->mSampleTime : 0.0;
        st->render_cb(st->cb_ctx, valid, stime, inNumberFrames, st->configured_channels, st->channel_ptrs);
    }
    return noErr;
}

static void tlm_auhal_prop_listener(void *inRefCon, AudioUnit inUnit, AudioUnitPropertyID inID, AudioUnitScope inScope, AudioUnitElement inElement) {
    (void)inScope;
    (void)inElement;
    TlmAuhalState *st = (TlmAuhalState *)inRefCon;
    if (inID == kAudioOutputUnitProperty_IsRunning) {
        if (!__c11_atomic_load(&st->wants_running, __ATOMIC_ACQUIRE) || tlm_auhal_query_running(inUnit)) {
            return;
        }
        __c11_atomic_store(&st->wants_running, false, __ATOMIC_RELEASE);
    } else if (inID == kAudioUnitProperty_StreamFormat) {
        double r = 0;
        uint32_t ch = 0;
        if (tlm_auhal_hw_shape(inUnit, &r, &ch) && r == st->configured_rate && ch == st->configured_channels) {
            return;
        }
    }
    if (st->changed_cb) st->changed_cb(st->cb_ctx);
}

void *tlm_auhal_create(
    uint32_t device_id,
    uintptr_t cb_ctx,
    TlmAuhalRenderFn render_cb,
    TlmAudioChangedFn changed_cb,
    double *out_rate,
    uint32_t *out_channels
) {
    AudioComponentDescription desc = {
        .componentType = kAudioUnitType_Output,
        .componentSubType = kAudioUnitSubType_HALOutput,
        .componentManufacturer = kAudioUnitManufacturer_Apple,
        .componentFlags = 0,
        .componentFlagsMask = 0,
    };
    AudioComponent comp = AudioComponentFindNext(NULL, &desc);
    if (!comp) return NULL;
    AudioUnit unit = NULL;
    if (AudioComponentInstanceNew(comp, &unit) != noErr || !unit) return NULL;

    UInt32 disabled = 0, enabled = 1;
    AudioDeviceID dev = device_id;
    if (AudioUnitSetProperty(unit, kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Output, 0, &disabled, sizeof(UInt32)) != noErr ||
        AudioUnitSetProperty(unit, kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Input, 1, &enabled, sizeof(UInt32)) != noErr ||
        AudioUnitSetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &dev, sizeof(AudioDeviceID)) != noErr) {
        AudioComponentInstanceDispose(unit);
        return NULL;
    }

    double rate = 0;
    uint32_t channels = 0;
    if (!tlm_auhal_hw_shape(unit, &rate, &channels)) {
        AudioComponentInstanceDispose(unit);
        return NULL;
    }

    AudioStreamBasicDescription clientFmt;
    memset(&clientFmt, 0, sizeof(clientFmt));
    clientFmt.mSampleRate = rate;
    clientFmt.mFormatID = kAudioFormatLinearPCM;
    clientFmt.mFormatFlags = kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked | kAudioFormatFlagIsNonInterleaved;
    clientFmt.mBytesPerPacket = sizeof(float);
    clientFmt.mFramesPerPacket = 1;
    clientFmt.mBytesPerFrame = sizeof(float);
    clientFmt.mChannelsPerFrame = channels;
    clientFmt.mBitsPerChannel = 32;
    if (AudioUnitSetProperty(unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Output, 1, &clientFmt, sizeof(clientFmt)) != noErr) {
        AudioComponentInstanceDispose(unit);
        return NULL;
    }

    UInt32 unitMax = 0, sz = sizeof(UInt32);
    AudioUnitGetProperty(unit, kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitScope_Global, 0, &unitMax, &sz);
    UInt32 maxFrames = unitMax > 8192 ? unitMax : 8192;
    AudioUnitSetProperty(unit, kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitScope_Global, 0, &maxFrames, sizeof(UInt32));

    TlmAuhalState *st = (TlmAuhalState *)calloc(1, sizeof(TlmAuhalState));
    st->unit = unit;
    st->configured_rate = rate;
    st->configured_channels = channels;
    st->max_frames = maxFrames;
    st->samples = (float *)calloc((size_t)channels * (size_t)maxFrames, sizeof(float));
    st->channel_ptrs = (const float **)calloc(channels, sizeof(float *));
    size_t ablBytes = sizeof(AudioBufferList) + (channels > 1 ? (channels - 1) * sizeof(AudioBuffer) : 0);
    st->buffer_list = (AudioBufferList *)calloc(1, ablBytes);
    st->cb_ctx = cb_ctx;
    st->render_cb = render_cb;
    st->changed_cb = changed_cb;
    __c11_atomic_store(&st->wants_running, false, __ATOMIC_RELAXED);

    AURenderCallbackStruct cb = {tlm_auhal_input_callback, st};
    if (AudioUnitSetProperty(unit, kAudioOutputUnitProperty_SetInputCallback, kAudioUnitScope_Global, 0, &cb, sizeof(cb)) != noErr ||
        AudioUnitAddPropertyListener(unit, kAudioUnitProperty_StreamFormat, tlm_auhal_prop_listener, st) != noErr ||
        AudioUnitAddPropertyListener(unit, kAudioOutputUnitProperty_IsRunning, tlm_auhal_prop_listener, st) != noErr) {
        AudioUnitRemovePropertyListenerWithUserData(unit, kAudioUnitProperty_StreamFormat, tlm_auhal_prop_listener, st);
        AudioUnitRemovePropertyListenerWithUserData(unit, kAudioOutputUnitProperty_IsRunning, tlm_auhal_prop_listener, st);
        AudioComponentInstanceDispose(unit);
        free(st->buffer_list);
        free(st->channel_ptrs);
        free(st->samples);
        free(st);
        return NULL;
    }

    if (out_rate) *out_rate = rate;
    if (out_channels) *out_channels = channels;
    return st;
}

int32_t tlm_auhal_prepare(void *ptr) {
    if (!ptr) return -1;
    TlmAuhalState *st = (TlmAuhalState *)ptr;
    if (st->initialized) return 0;
    OSStatus res = AudioUnitInitialize(st->unit);
    if (res == noErr) st->initialized = true;
    return (int32_t)res;
}

int32_t tlm_auhal_start(void *ptr) {
    if (!ptr) return -1;
    TlmAuhalState *st = (TlmAuhalState *)ptr;
    if (!st->initialized) {
        int32_t prep = tlm_auhal_prepare(ptr);
        if (prep != 0) return prep;
    }
    __c11_atomic_store(&st->wants_running, true, __ATOMIC_RELEASE);
    OSStatus res = AudioOutputUnitStart(st->unit);
    if (res != noErr) {
        __c11_atomic_store(&st->wants_running, false, __ATOMIC_RELEASE);
    }
    return (int32_t)res;
}

void tlm_auhal_stop(void *ptr) {
    if (!ptr) return;
    TlmAuhalState *st = (TlmAuhalState *)ptr;
    __c11_atomic_store(&st->wants_running, false, __ATOMIC_RELEASE);
    AudioOutputUnitStop(st->unit);
}

bool tlm_auhal_is_running(void *ptr) {
    if (!ptr) return false;
    TlmAuhalState *st = (TlmAuhalState *)ptr;
    return tlm_auhal_query_running(st->unit);
}

bool tlm_auhal_current_shape(void *ptr, double *out_rate, uint32_t *out_channels) {
    if (!ptr) return false;
    TlmAuhalState *st = (TlmAuhalState *)ptr;
    return tlm_auhal_hw_shape(st->unit, out_rate, out_channels);
}

void tlm_auhal_free(void *ptr) {
    if (!ptr) return;
    TlmAuhalState *st = (TlmAuhalState *)ptr;
    __c11_atomic_store(&st->wants_running, false, __ATOMIC_RELEASE);
    AudioUnitRemovePropertyListenerWithUserData(st->unit, kAudioUnitProperty_StreamFormat, tlm_auhal_prop_listener, st);
    AudioUnitRemovePropertyListenerWithUserData(st->unit, kAudioOutputUnitProperty_IsRunning, tlm_auhal_prop_listener, st);
    AudioOutputUnitStop(st->unit);
    AURenderCallbackStruct empty = {NULL, NULL};
    AudioUnitSetProperty(st->unit, kAudioOutputUnitProperty_SetInputCallback, kAudioUnitScope_Global, 0, &empty, sizeof(empty));
    AudioUnitUninitialize(st->unit);
    AudioComponentInstanceDispose(st->unit);
    free(st->buffer_list);
    free(st->channel_ptrs);
    free(st->samples);
    free(st);
}

// --- AVAudioFile + AVAudioConverter 16 kHz loader ---
// Loads any finite audio file supported by AVAudioFile, selects the strongest DC-removed channel,
// and resamples to 16 kHz mono Float32 using AVSampleRateConverterAlgorithm_Normal.
bool tlm_load_and_resample_16k(
    const char *path,
    float **out_samples,
    size_t *out_len,
    uint32_t *out_channels,
    uint32_t *out_selected_channel,
    double *out_source_rate,
    int64_t *out_source_frames
) {
    if (!path || !out_samples || !out_len) return false;
    *out_samples = NULL;
    *out_len = 0;
    @autoreleasepool {
        NSString *nsPath = [NSString stringWithUTF8String:path];
        if (!nsPath) return false;
        NSURL *url = [NSURL fileURLWithPath:nsPath];
        NSError *err = nil;
        AVAudioFile *file = [[AVAudioFile alloc] initForReading:url commonFormat:AVAudioPCMFormatFloat32 interleaved:NO error:&err];
        if (!file || err) return false;
        double rate = file.processingFormat.sampleRate;
        uint32_t chCount = file.processingFormat.channelCount;
        int64_t totalFrames = file.length;
        if (!isfinite(rate) || rate <= 0 || chCount == 0 || totalFrames < 0) return false;

        if (out_channels) *out_channels = chCount;
        if (out_source_rate) *out_source_rate = rate;
        if (out_source_frames) *out_source_frames = totalFrames;

        if (totalFrames == 0) {
            if (out_selected_channel) *out_selected_channel = 0;
            *out_samples = (float *)calloc(1, sizeof(float));
            *out_len = 0;
            return true;
        }

        AVAudioPCMBuffer *srcBuf = [[AVAudioPCMBuffer alloc] initWithPCMFormat:file.processingFormat frameCapacity:32768];
        if (!srcBuf) return false;

        uint32_t bestChannel = 0;
        if (chCount > 1) {
            double *sums = (double *)calloc(chCount, sizeof(double));
            double *squares = (double *)calloc(chCount, sizeof(double));
            while (file.framePosition < totalFrames) {
                err = nil;
                if (![file readIntoBuffer:srcBuf frameCount:srcBuf.frameCapacity error:&err] || srcBuf.frameLength == 0 || !srcBuf.floatChannelData) {
                    free(sums); free(squares); return false;
                }
                for (uint32_t ch = 0; ch < chCount; ch++) {
                    const float *data = srcBuf.floatChannelData[ch];
                    for (uint32_t f = 0; f < srcBuf.frameLength; f++) {
                        double v = (double)data[f];
                        if (!isfinite(v)) { free(sums); free(squares); return false; }
                        sums[ch] += v;
                        squares[ch] += v * v;
                    }
                }
            }
            double bestScore = -1.0;
            for (uint32_t ch = 0; ch < chCount; ch++) {
                double sc = squares[ch] - (sums[ch] * sums[ch]) / (double)totalFrames;
                if (sc < 0) sc = 0;
                if (ch == 0 || sc > bestScore) { bestScore = sc; bestChannel = ch; }
            }
            free(sums);
            free(squares);
            file.framePosition = 0;
        }
        if (out_selected_channel) *out_selected_channel = bestChannel;

        AVAudioFormat *monoFmt = [[AVAudioFormat alloc] initStandardFormatWithSampleRate:rate channels:1];
        AVAudioFormat *targetFmt = [[AVAudioFormat alloc] initStandardFormatWithSampleRate:16000.0 channels:1];
        if (!monoFmt || !targetFmt) return false;
        AVAudioConverter *conv = [[AVAudioConverter alloc] initFromFormat:monoFmt toFormat:targetFmt];
        if (!conv) return false;
        conv.sampleRateConverterQuality = (rate > 48000.0) ? AVAudioQualityMax : AVAudioQualityMedium;
        conv.sampleRateConverterAlgorithm = AVSampleRateConverterAlgorithm_Normal;

        AVAudioPCMBuffer *inBuf = [[AVAudioPCMBuffer alloc] initWithPCMFormat:monoFmt frameCapacity:32768];
        AVAudioPCMBuffer *outBuf = [[AVAudioPCMBuffer alloc] initWithPCMFormat:targetFmt frameCapacity:4096];
        if (!inBuf || !outBuf) return false;

        double est = (double)totalFrames * 16000.0 / rate;
        if (!isfinite(est) || est >= (double)(INT32_MAX - 4096)) return false;
        size_t expected = (size_t)llround(est);
        size_t cap = expected + 4096;
        float *acc = (float *)malloc((cap > 0 ? cap : 1) * sizeof(float));
        if (!acc) return false;
        size_t count = 0;
        __block bool readFailed = false;

        while (true) {
            outBuf.frameLength = 0;
            NSError *convErr = nil;
            AVAudioConverterOutputStatus status = [conv convertToBuffer:outBuf error:&convErr withInputFromBlock:^AVAudioBuffer *(AVAudioPacketCount req, AVAudioConverterInputStatus *inStatus) {
                if (file.framePosition >= totalFrames || readFailed) {
                    *inStatus = AVAudioConverterInputStatus_EndOfStream;
                    return nil;
                }
                AVAudioFrameCount toRead = req < srcBuf.frameCapacity ? (req > 1 ? req : 1) : srcBuf.frameCapacity;
                NSError *rErr = nil;
                if (![file readIntoBuffer:srcBuf frameCount:toRead error:&rErr] || srcBuf.frameLength == 0 || !srcBuf.floatChannelData) {
                    readFailed = true;
                    *inStatus = AVAudioConverterInputStatus_EndOfStream;
                    return nil;
                }
                const float *chPtr = srcBuf.floatChannelData[bestChannel];
                for (uint32_t i = 0; i < srcBuf.frameLength; i++) {
                    if (!isfinite(chPtr[i])) {
                        readFailed = true;
                        *inStatus = AVAudioConverterInputStatus_EndOfStream;
                        return nil;
                    }
                }
                inBuf.frameLength = srcBuf.frameLength;
                memcpy(inBuf.floatChannelData[0], chPtr, srcBuf.frameLength * sizeof(float));
                *inStatus = AVAudioConverterInputStatus_HaveData;
                return inBuf;
            }];
            if (readFailed || convErr || status == AVAudioConverterOutputStatus_Error || !outBuf.floatChannelData) {
                free(acc);
                return false;
            }
            if (count + outBuf.frameLength > expected + 4096) {
                free(acc);
                return false;
            }
            if (outBuf.frameLength > 0) {
                memcpy(acc + count, outBuf.floatChannelData[0], outBuf.frameLength * sizeof(float));
                count += outBuf.frameLength;
            }
            if (status == AVAudioConverterOutputStatus_EndOfStream) break;
            if (outBuf.frameLength == 0) {
                free(acc);
                return false;
            }
        }
        int64_t diff = (int64_t)count - (int64_t)expected;
        if (llabs(diff) > 1) {
            free(acc);
            return false;
        }
        if (count > expected) count = expected;
        *out_samples = acc;
        *out_len = count;
        return true;
    }
}
