// CamCraft DirectShow Virtual Camera (User-Space Source Filter)
// Zero external SDK dependencies — compiles directly with MSVC + standard Windows SDK.
// Reads YUY2 (YUYV) frames from Windows Shared Memory ("Local\\CamCraftVcamFrame_v1").

#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <dshow.h>
#include <strmif.h>
#include <amvideo.h>
#include <dvdmedia.h>
#include <uuids.h>
#include <ks.h>
#include <ksmedia.h>
#include <atomic>
#include <cstdint>
#include <cstring>
#include <thread>
#include <vector>

#pragma comment(lib, "strmiids.lib")
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "oleaut32.lib")
#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "user32.lib")

// {C4A3C2A1-7B8E-4F90-9A1B-C4A3C2A10001}
static const GUID CLSID_CamCraftVcam = {
    0xc4a3c2a1, 0x7b8e, 0x4f90, {0x9a, 0x1b, 0xc4, 0xa3, 0xc2, 0xa1, 0x00, 0x01}
};
static const wchar_t* kClsidString = L"{C4A3C2A1-7B8E-4F90-9A1B-C4A3C2A10001}";
static const wchar_t* kFriendlyName = L"CamCraft Camera";
static const wchar_t* kShmName = L"Local\\CamCraftVcamFrame_v1";
static const wchar_t* kMutexName = L"Local\\CamCraftVcamMutex_v1";

static constexpr uint32_t kShmMagic = 0x43435643u; // "CCVC"
static constexpr uint32_t kShmVersion = 1u;
static constexpr uint32_t kShmMaxPayload = 8u * 1024u * 1024u; // 8 MiB (up to 1440p YUY2)

#pragma pack(push, 1)
struct SharedFrameHeader {
    uint32_t magic;
    uint32_t version;
    uint32_t width;
    uint32_t height;
    uint32_t stride;
    uint32_t format;      // 1 = YUY2
    uint64_t frame_seq;
    uint64_t timestamp_us;
    uint32_t max_payload;
    uint32_t data_len;
    uint8_t reserved[24];
};
#pragma pack(pop)

static_assert(sizeof(SharedFrameHeader) == 64, "SharedFrameHeader must be 64 bytes");

static HINSTANCE g_hModule = nullptr;
static std::atomic<LONG> g_dllRefCount{0};

struct VideoPreset {
    int width;
    int height;
    int fps;
};

static const VideoPreset kPresets[] = {
    {1280, 720, 30},
    {1920, 1080, 30},
    {640, 480, 30},
};
static constexpr int kPresetCount = sizeof(kPresets) / sizeof(kPresets[0]);

static void FreeMediaTypeFields(AM_MEDIA_TYPE& mt) {
    if (mt.cbFormat != 0 && mt.pbFormat != nullptr) {
        CoTaskMemFree(mt.pbFormat);
        mt.cbFormat = 0;
        mt.pbFormat = nullptr;
    }
    if (mt.pUnk != nullptr) {
        mt.pUnk->Release();
        mt.pUnk = nullptr;
    }
}

static HRESULT CopyMediaType(AM_MEDIA_TYPE* dst, const AM_MEDIA_TYPE* src) {
    if (!dst || !src) return E_POINTER;
    *dst = *src;
    if (src->cbFormat > 0 && src->pbFormat != nullptr) {
        dst->pbFormat = static_cast<BYTE*>(CoTaskMemAlloc(src->cbFormat));
        if (!dst->pbFormat) {
            dst->cbFormat = 0;
            return E_OUTOFMEMORY;
        }
        std::memcpy(dst->pbFormat, src->pbFormat, src->cbFormat);
    } else {
        dst->pbFormat = nullptr;
        dst->cbFormat = 0;
    }
    if (dst->pUnk) {
        dst->pUnk->AddRef();
    }
    return S_OK;
}

static HRESULT BuildYuy2MediaType(AM_MEDIA_TYPE* mt, int width, int height, int fps) {
    if (!mt) return E_POINTER;
    std::memset(mt, 0, sizeof(AM_MEDIA_TYPE));
    auto* vih = static_cast<VIDEOINFOHEADER*>(CoTaskMemAlloc(sizeof(VIDEOINFOHEADER)));
    if (!vih) return E_OUTOFMEMORY;
    std::memset(vih, 0, sizeof(VIDEOINFOHEADER));

    const DWORD imageSize = static_cast<DWORD>(width * height * 2);
    vih->rcSource = {0, 0, width, height};
    vih->rcTarget = {0, 0, width, height};
    vih->dwBitRate = imageSize * static_cast<DWORD>(fps) * 8;
    vih->AvgTimePerFrame = 10000000LL / fps;
    vih->bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    vih->bmiHeader.biWidth = width;
    vih->bmiHeader.biHeight = height;
    vih->bmiHeader.biPlanes = 1;
    vih->bmiHeader.biBitCount = 16;
    vih->bmiHeader.biCompression = MAKEFOURCC('Y', 'U', 'Y', '2');
    vih->bmiHeader.biSizeImage = imageSize;

    mt->majortype = MEDIATYPE_Video;
    mt->subtype = MEDIASUBTYPE_YUY2;
    mt->bFixedSizeSamples = TRUE;
    mt->bTemporalCompression = FALSE;
    mt->lSampleSize = imageSize;
    mt->formattype = FORMAT_VideoInfo;
    mt->cbFormat = sizeof(VIDEOINFOHEADER);
    mt->pbFormat = reinterpret_cast<BYTE*>(vih);
    return S_OK;
}

class CamCraftFilter;
class CamCraftPin;

// ==================== IEnumMediaTypes ====================
class CamCraftEnumMediaTypes final : public IEnumMediaTypes {
    std::atomic<LONG> refCount_{1};
    int index_ = 0;

public:
    CamCraftEnumMediaTypes() { g_dllRefCount.fetch_add(1); }
    ~CamCraftEnumMediaTypes() { g_dllRefCount.fetch_sub(1); }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IEnumMediaTypes) {
            *ppv = static_cast<IEnumMediaTypes*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return refCount_.fetch_add(1) + 1; }
    ULONG STDMETHODCALLTYPE Release() override {
        LONG c = refCount_.fetch_sub(1) - 1;
        if (c == 0) delete this;
        return c;
    }

    HRESULT STDMETHODCALLTYPE Next(ULONG cMediaTypes, AM_MEDIA_TYPE** ppMediaTypes, ULONG* pcFetched) override {
        if (!ppMediaTypes) return E_POINTER;
        ULONG fetched = 0;
        while (fetched < cMediaTypes && index_ < kPresetCount) {
            auto* mt = static_cast<AM_MEDIA_TYPE*>(CoTaskMemAlloc(sizeof(AM_MEDIA_TYPE)));
            if (!mt) return E_OUTOFMEMORY;
            const auto& p = kPresets[index_++];
            if (FAILED(BuildYuy2MediaType(mt, p.width, p.height, p.fps))) {
                CoTaskMemFree(mt);
                return E_OUTOFMEMORY;
            }
            ppMediaTypes[fetched++] = mt;
        }
        if (pcFetched) *pcFetched = fetched;
        return (fetched == cMediaTypes) ? S_OK : S_FALSE;
    }

    HRESULT STDMETHODCALLTYPE Skip(ULONG cMediaTypes) override {
        index_ += static_cast<int>(cMediaTypes);
        return (index_ <= kPresetCount) ? S_OK : S_FALSE;
    }

    HRESULT STDMETHODCALLTYPE Reset() override {
        index_ = 0;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE Clone(IEnumMediaTypes** ppEnum) override {
        if (!ppEnum) return E_POINTER;
        auto* clone = new CamCraftEnumMediaTypes();
        clone->index_ = index_;
        *ppEnum = clone;
        return S_OK;
    }
};

// ==================== IEnumPins ====================
class CamCraftEnumPins final : public IEnumPins {
    std::atomic<LONG> refCount_{1};
    IPin* pin_;
    bool done_ = false;

public:
    explicit CamCraftEnumPins(IPin* pin) : pin_(pin) {
        g_dllRefCount.fetch_add(1);
        if (pin_) pin_->AddRef();
    }
    ~CamCraftEnumPins() {
        if (pin_) pin_->Release();
        g_dllRefCount.fetch_sub(1);
    }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IEnumPins) {
            *ppv = static_cast<IEnumPins*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return refCount_.fetch_add(1) + 1; }
    ULONG STDMETHODCALLTYPE Release() override {
        LONG c = refCount_.fetch_sub(1) - 1;
        if (c == 0) delete this;
        return c;
    }

    HRESULT STDMETHODCALLTYPE Next(ULONG cPins, IPin** ppPins, ULONG* pcFetched) override {
        if (!ppPins) return E_POINTER;
        ULONG fetched = 0;
        if (!done_ && cPins > 0 && pin_) {
            ppPins[0] = pin_;
            pin_->AddRef();
            done_ = true;
            fetched = 1;
        }
        if (pcFetched) *pcFetched = fetched;
        return (fetched == cPins) ? S_OK : S_FALSE;
    }

    HRESULT STDMETHODCALLTYPE Skip(ULONG cPins) override {
        if (cPins > 0) done_ = true;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE Reset() override {
        done_ = false;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE Clone(IEnumPins** ppEnum) override {
        if (!ppEnum) return E_POINTER;
        auto* c = new CamCraftEnumPins(pin_);
        c->done_ = done_;
        *ppEnum = c;
        return S_OK;
    }
};

// ==================== Output Pin (IPin + IAMStreamConfig + IKsPropertySet) ====================
class CamCraftPin final : public IPin, public IAMStreamConfig, public IKsPropertySet {
    std::atomic<LONG> refCount_{1};
    CamCraftFilter* filter_;
    IPin* connectedPin_ = nullptr;
    IMemInputPin* memInputPin_ = nullptr;
    IMemAllocator* allocator_ = nullptr;
    AM_MEDIA_TYPE mediaType_{};
    int width_ = 1280;
    int height_ = 720;
    int fps_ = 30;
    std::atomic<bool> streaming_{false};
    std::thread worker_;
    CRITICAL_SECTION cs_;

    void StreamingLoop();
    void FillStandbyYuy2(uint8_t* dst, int w, int h, uint64_t tick);

public:
    explicit CamCraftPin(CamCraftFilter* filter) : filter_(filter) {
        g_dllRefCount.fetch_add(1);
        InitializeCriticalSection(&cs_);
        BuildYuy2MediaType(&mediaType_, width_, height_, fps_);
    }

    ~CamCraftPin() {
        StopStreaming();
        Disconnect();
        FreeMediaTypeFields(mediaType_);
        DeleteCriticalSection(&cs_);
        g_dllRefCount.fetch_sub(1);
    }

    void StartStreaming();
    void StopStreaming();

    // IUnknown
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IPin) {
            *ppv = static_cast<IPin*>(this);
        } else if (riid == IID_IAMStreamConfig) {
            *ppv = static_cast<IAMStreamConfig*>(this);
        } else if (riid == IID_IKsPropertySet) {
            *ppv = static_cast<IKsPropertySet*>(this);
        } else {
            *ppv = nullptr;
            return E_NOINTERFACE;
        }
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return refCount_.fetch_add(1) + 1; }
    ULONG STDMETHODCALLTYPE Release() override {
        LONG c = refCount_.fetch_sub(1) - 1;
        if (c == 0) delete this;
        return c;
    }

    // IPin
    HRESULT STDMETHODCALLTYPE Connect(IPin* pReceivePin, const AM_MEDIA_TYPE* pmt) override {
        if (!pReceivePin) return E_POINTER;
        EnterCriticalSection(&cs_);
        if (connectedPin_) {
            LeaveCriticalSection(&cs_);
            return VFW_E_ALREADY_CONNECTED;
        }

        AM_MEDIA_TYPE candidate{};
        if (pmt && pmt->majortype == MEDIATYPE_Video && pmt->subtype == MEDIASUBTYPE_YUY2 &&
            pmt->formattype == FORMAT_VideoInfo && pmt->cbFormat >= sizeof(VIDEOINFOHEADER)) {
            CopyMediaType(&candidate, pmt);
            auto* vih = reinterpret_cast<VIDEOINFOHEADER*>(candidate.pbFormat);
            width_ = vih->bmiHeader.biWidth > 0 ? vih->bmiHeader.biWidth : 1280;
            height_ = vih->bmiHeader.biHeight != 0 ? (vih->bmiHeader.biHeight > 0 ? vih->bmiHeader.biHeight : -vih->bmiHeader.biHeight) : 720;
        } else {
            CopyMediaType(&candidate, &mediaType_);
        }

        HRESULT hr = pReceivePin->ReceiveConnection(this, &candidate);
        if (FAILED(hr)) {
            FreeMediaTypeFields(candidate);
            LeaveCriticalSection(&cs_);
            return hr;
        }

        IMemInputPin* memIn = nullptr;
        hr = pReceivePin->QueryInterface(IID_IMemInputPin, reinterpret_cast<void**>(&memIn));
        if (FAILED(hr) || !memIn) {
            pReceivePin->Disconnect();
            FreeMediaTypeFields(candidate);
            LeaveCriticalSection(&cs_);
            return VFW_E_NO_TRANSPORT;
        }

        IMemAllocator* alloc = nullptr;
        hr = memIn->GetAllocator(&alloc);
        if (FAILED(hr) || !alloc) {
            hr = CoCreateInstance(CLSID_MemoryAllocator, nullptr, CLSCTX_INPROC_SERVER,
                                  IID_IMemAllocator, reinterpret_cast<void**>(&alloc));
        }
        if (FAILED(hr) || !alloc) {
            memIn->Release();
            pReceivePin->Disconnect();
            FreeMediaTypeFields(candidate);
            LeaveCriticalSection(&cs_);
            return hr;
        }

        ALLOCATOR_PROPERTIES req{}, actual{};
        req.cBuffers = 2;
        req.cbBuffer = width_ * height_ * 2;
        req.cbAlign = 1;
        req.cbPrefix = 0;
        alloc->SetProperties(&req, &actual);
        memIn->NotifyAllocator(alloc, FALSE);

        FreeMediaTypeFields(mediaType_);
        mediaType_ = candidate;
        connectedPin_ = pReceivePin;
        connectedPin_->AddRef();
        memInputPin_ = memIn;
        allocator_ = alloc;

        LeaveCriticalSection(&cs_);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE ReceiveConnection(IPin*, const AM_MEDIA_TYPE*) override {
        return E_UNEXPECTED;
    }

    HRESULT STDMETHODCALLTYPE Disconnect() override {
        EnterCriticalSection(&cs_);
        if (allocator_) {
            allocator_->Decommit();
            allocator_->Release();
            allocator_ = nullptr;
        }
        if (memInputPin_) {
            memInputPin_->Release();
            memInputPin_ = nullptr;
        }
        if (connectedPin_) {
            connectedPin_->Release();
            connectedPin_ = nullptr;
        }
        LeaveCriticalSection(&cs_);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE ConnectedTo(IPin** pPin) override {
        if (!pPin) return E_POINTER;
        EnterCriticalSection(&cs_);
        *pPin = connectedPin_;
        if (connectedPin_) connectedPin_->AddRef();
        HRESULT hr = connectedPin_ ? S_OK : VFW_E_NOT_CONNECTED;
        LeaveCriticalSection(&cs_);
        return hr;
    }

    HRESULT STDMETHODCALLTYPE ConnectionMediaType(AM_MEDIA_TYPE* pmt) override {
        if (!pmt) return E_POINTER;
        EnterCriticalSection(&cs_);
        HRESULT hr = connectedPin_ ? CopyMediaType(pmt, &mediaType_) : VFW_E_NOT_CONNECTED;
        LeaveCriticalSection(&cs_);
        return hr;
    }

    HRESULT STDMETHODCALLTYPE QueryPinInfo(PIN_INFO* pInfo) override;
    HRESULT STDMETHODCALLTYPE QueryDirection(PIN_DIRECTION* pPinDir) override {
        if (!pPinDir) return E_POINTER;
        *pPinDir = PINDIR_OUTPUT;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryId(LPWSTR* Id) override {
        if (!Id) return E_POINTER;
        const wchar_t* name = L"Capture";
        size_t bytes = (wcslen(name) + 1) * sizeof(wchar_t);
        *Id = static_cast<LPWSTR>(CoTaskMemAlloc(bytes));
        if (!*Id) return E_OUTOFMEMORY;
        std::memcpy(*Id, name, bytes);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryAccept(const AM_MEDIA_TYPE* pmt) override {
        if (!pmt) return E_POINTER;
        if (pmt->majortype == MEDIATYPE_Video && pmt->subtype == MEDIASUBTYPE_YUY2 &&
            pmt->formattype == FORMAT_VideoInfo) {
            return S_OK;
        }
        return S_FALSE;
    }
    HRESULT STDMETHODCALLTYPE EnumMediaTypes(IEnumMediaTypes** ppEnum) override {
        if (!ppEnum) return E_POINTER;
        *ppEnum = new CamCraftEnumMediaTypes();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryInternalConnections(IPin**, ULONG*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE EndOfStream() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE BeginFlush() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE EndFlush() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE NewSegment(REFERENCE_TIME, REFERENCE_TIME, double) override { return S_OK; }

    // IAMStreamConfig
    HRESULT STDMETHODCALLTYPE SetFormat(AM_MEDIA_TYPE* pmt) override {
        if (!pmt) return E_POINTER;
        if (pmt->majortype != MEDIATYPE_Video || pmt->subtype != MEDIASUBTYPE_YUY2 ||
            pmt->formattype != FORMAT_VideoInfo || pmt->cbFormat < sizeof(VIDEOINFOHEADER)) {
            return VFW_E_TYPE_NOT_ACCEPTED;
        }
        EnterCriticalSection(&cs_);
        auto* vih = reinterpret_cast<VIDEOINFOHEADER*>(pmt->pbFormat);
        width_ = vih->bmiHeader.biWidth > 0 ? vih->bmiHeader.biWidth : 1280;
        height_ = vih->bmiHeader.biHeight != 0 ? (vih->bmiHeader.biHeight > 0 ? vih->bmiHeader.biHeight : -vih->bmiHeader.biHeight) : 720;
        if (vih->AvgTimePerFrame > 0) {
            fps_ = static_cast<int>(10000000LL / vih->AvgTimePerFrame);
            if (fps_ < 1 || fps_ > 120) fps_ = 30;
        }
        FreeMediaTypeFields(mediaType_);
        CopyMediaType(&mediaType_, pmt);
        LeaveCriticalSection(&cs_);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GetFormat(AM_MEDIA_TYPE** ppmt) override {
        if (!ppmt) return E_POINTER;
        auto* mt = static_cast<AM_MEDIA_TYPE*>(CoTaskMemAlloc(sizeof(AM_MEDIA_TYPE)));
        if (!mt) return E_OUTOFMEMORY;
        EnterCriticalSection(&cs_);
        HRESULT hr = CopyMediaType(mt, &mediaType_);
        LeaveCriticalSection(&cs_);
        if (FAILED(hr)) {
            CoTaskMemFree(mt);
            return hr;
        }
        *ppmt = mt;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GetNumberOfCapabilities(int* piCount, int* piSize) override {
        if (!piCount || !piSize) return E_POINTER;
        *piCount = kPresetCount;
        *piSize = sizeof(VIDEO_STREAM_CONFIG_CAPS);
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GetStreamCaps(int iIndex, AM_MEDIA_TYPE** ppmt, BYTE* pSCC) override {
        if (iIndex < 0 || iIndex >= kPresetCount) return S_FALSE;
        if (!ppmt || !pSCC) return E_POINTER;

        const auto& p = kPresets[iIndex];
        auto* mt = static_cast<AM_MEDIA_TYPE*>(CoTaskMemAlloc(sizeof(AM_MEDIA_TYPE)));
        if (!mt) return E_OUTOFMEMORY;
        HRESULT hr = BuildYuy2MediaType(mt, p.width, p.height, p.fps);
        if (FAILED(hr)) {
            CoTaskMemFree(mt);
            return hr;
        }
        *ppmt = mt;

        auto* caps = reinterpret_cast<VIDEO_STREAM_CONFIG_CAPS*>(pSCC);
        std::memset(caps, 0, sizeof(VIDEO_STREAM_CONFIG_CAPS));
        caps->guid = FORMAT_VideoInfo;
        caps->VideoStandard = AnalogVideo_None;
        caps->InputSize = {p.width, p.height};
        caps->MinCroppingSize = {p.width, p.height};
        caps->MaxCroppingSize = {p.width, p.height};
        caps->CropGranularityX = 1;
        caps->CropGranularityY = 1;
        caps->MinOutputSize = {p.width, p.height};
        caps->MaxOutputSize = {p.width, p.height};
        caps->OutputGranularityX = 1;
        caps->OutputGranularityY = 1;
        caps->MinFrameInterval = 10000000LL / 60;
        caps->MaxFrameInterval = 10000000LL / 15;
        caps->MinBitsPerSecond = p.width * p.height * 16 * 15;
        caps->MaxBitsPerSecond = p.width * p.height * 16 * 60;
        return S_OK;
    }

    // IKsPropertySet
    HRESULT STDMETHODCALLTYPE Set(REFGUID, DWORD, LPVOID, DWORD, LPVOID, DWORD) override {
        return E_NOTIMPL;
    }
    HRESULT STDMETHODCALLTYPE Get(REFGUID guidPropSet, DWORD dwPropID, LPVOID, DWORD,
                                  LPVOID pPropData, DWORD cbPropData, DWORD* pcbReturned) override {
        if (guidPropSet != AMPROPSETID_Pin || dwPropID != AMPROPERTY_PIN_CATEGORY) {
            return E_PROP_ID_UNSUPPORTED;
        }
        if (pcbReturned) *pcbReturned = sizeof(GUID);
        if (!pPropData) return S_OK;
        if (cbPropData < sizeof(GUID)) return E_UNEXPECTED;
        *reinterpret_cast<GUID*>(pPropData) = PIN_CATEGORY_CAPTURE;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QuerySupported(REFGUID guidPropSet, DWORD dwPropID, DWORD* pTypeSupport) override {
        if (guidPropSet != AMPROPSETID_Pin || dwPropID != AMPROPERTY_PIN_CATEGORY) {
            return E_PROP_ID_UNSUPPORTED;
        }
        if (pTypeSupport) *pTypeSupport = KSPROPERTY_SUPPORT_GET;
        return S_OK;
    }
};

// ==================== IBaseFilter ====================
class CamCraftFilter final : public IBaseFilter {
    std::atomic<LONG> refCount_{1};
    FILTER_STATE state_ = State_Stopped;
    IFilterGraph* graph_ = nullptr;
    IReferenceClock* clock_ = nullptr;
    CamCraftPin* pin_ = nullptr;
    wchar_t name_[128] = L"CamCraft Camera";

public:
    CamCraftFilter() {
        g_dllRefCount.fetch_add(1);
        pin_ = new CamCraftPin(this);
    }

    ~CamCraftFilter() {
        if (pin_) {
            pin_->StopStreaming();
            pin_->Release();
            pin_ = nullptr;
        }
        if (clock_) {
            clock_->Release();
            clock_ = nullptr;
        }
        g_dllRefCount.fetch_sub(1);
    }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IPersist || riid == IID_IMediaFilter || riid == IID_IBaseFilter) {
            *ppv = static_cast<IBaseFilter*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return refCount_.fetch_add(1) + 1; }
    ULONG STDMETHODCALLTYPE Release() override {
        LONG c = refCount_.fetch_sub(1) - 1;
        if (c == 0) delete this;
        return c;
    }

    HRESULT STDMETHODCALLTYPE GetClassID(CLSID* pClassID) override {
        if (!pClassID) return E_POINTER;
        *pClassID = CLSID_CamCraftVcam;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE Stop() override {
        state_ = State_Stopped;
        if (pin_) pin_->StopStreaming();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Pause() override {
        state_ = State_Paused;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Run(REFERENCE_TIME) override {
        state_ = State_Running;
        if (pin_) pin_->StartStreaming();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetState(DWORD, FILTER_STATE* State) override {
        if (!State) return E_POINTER;
        *State = state_;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetSyncSource(IReferenceClock* pClock) override {
        if (clock_) clock_->Release();
        clock_ = pClock;
        if (clock_) clock_->AddRef();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetSyncSource(IReferenceClock** pClock) override {
        if (!pClock) return E_POINTER;
        *pClock = clock_;
        if (clock_) clock_->AddRef();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE EnumPins(IEnumPins** ppEnum) override {
        if (!ppEnum) return E_POINTER;
        *ppEnum = new CamCraftEnumPins(pin_);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE FindPin(LPCWSTR Id, IPin** ppPin) override {
        if (!ppPin) return E_POINTER;
        if (Id && wcscmp(Id, L"Capture") == 0 && pin_) {
            *ppPin = pin_;
            pin_->AddRef();
            return S_OK;
        }
        *ppPin = nullptr;
        return VFW_E_NOT_FOUND;
    }
    HRESULT STDMETHODCALLTYPE QueryFilterInfo(FILTER_INFO* pInfo) override {
        if (!pInfo) return E_POINTER;
        wcsncpy_s(pInfo->achName, name_, _TRUNCATE);
        pInfo->pGraph = graph_;
        if (graph_) graph_->AddRef();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE JoinFilterGraph(IFilterGraph* pGraph, LPCWSTR pName) override {
        graph_ = pGraph;
        if (pName) wcsncpy_s(name_, pName, _TRUNCATE);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryVendorInfo(LPWSTR* pVendorInfo) override {
        if (!pVendorInfo) return E_POINTER;
        *pVendorInfo = nullptr;
        return E_NOTIMPL;
    }
};

HRESULT STDMETHODCALLTYPE CamCraftPin::QueryPinInfo(PIN_INFO* pInfo) {
    if (!pInfo) return E_POINTER;
    pInfo->pFilter = filter_;
    if (filter_) filter_->AddRef();
    pInfo->dir = PINDIR_OUTPUT;
    wcsncpy_s(pInfo->achName, L"Capture", _TRUNCATE);
    return S_OK;
}

void CamCraftPin::StartStreaming() {
    if (streaming_.exchange(true)) return;
    if (allocator_) allocator_->Commit();
    worker_ = std::thread(&CamCraftPin::StreamingLoop, this);
}

void CamCraftPin::StopStreaming() {
    if (!streaming_.exchange(false)) return;
    if (worker_.joinable()) worker_.join();
    if (allocator_) allocator_->Decommit();
}

void CamCraftPin::FillStandbyYuy2(uint8_t* dst, int w, int h, uint64_t tick) {
    // Dark neutral standby frame (Y=24, U=128, V=128) with subtle moving top indicator bar
    for (int y = 0; y < h; ++y) {
        uint8_t* row = dst + static_cast<size_t>(y) * w * 2;
        uint8_t luma = (y < 6) ? static_cast<uint8_t>(60 + ((tick * 4) % 120)) : 22;
        for (int x = 0; x < w; x += 2) {
            row[x * 2 + 0] = luma;
            row[x * 2 + 1] = 128;
            row[x * 2 + 2] = luma;
            row[x * 2 + 3] = 128;
        }
    }
}

void CamCraftPin::StreamingLoop() {
    HANDLE hMap = nullptr;
    const uint8_t* shmBase = nullptr;
    HANDLE hMutex = nullptr;
    std::vector<uint8_t> localBuf;

    REFERENCE_TIME frameTime = 0;
    const REFERENCE_TIME frameDuration = 10000000LL / (fps_ > 0 ? fps_ : 30);
    const DWORD sleepMs = static_cast<DWORD>(1000 / (fps_ > 0 ? fps_ : 30));
    uint64_t tick = 0;

    while (streaming_.load()) {
        if (!shmBase) {
            hMap = OpenFileMappingW(FILE_MAP_READ, FALSE, kShmName);
            if (hMap) {
                shmBase = static_cast<const uint8_t*>(
                    MapViewOfFile(hMap, FILE_MAP_READ, 0, 0, sizeof(SharedFrameHeader) + kShmMaxPayload));
            }
            if (!hMutex) {
                hMutex = OpenMutexW(SYNCHRONIZE, FALSE, kMutexName);
            }
        }

        IMediaSample* sample = nullptr;
        if (allocator_ && SUCCEEDED(allocator_->GetBuffer(&sample, nullptr, nullptr, 0)) && sample) {
            BYTE* outPtr = nullptr;
            if (SUCCEEDED(sample->GetPointer(&outPtr)) && outPtr) {
                const int outW = width_;
                const int outH = height_;
                const size_t outBytes = static_cast<size_t>(outW) * outH * 2;
                bool copiedFromShm = false;

                if (shmBase && hMutex && WaitForSingleObject(hMutex, 10) == WAIT_OBJECT_0) {
                    const auto* hdr = reinterpret_cast<const SharedFrameHeader*>(shmBase);
                    if (hdr->magic == kShmMagic && hdr->version == kShmVersion &&
                        hdr->width > 0 && hdr->height > 0 && hdr->data_len <= kShmMaxPayload) {
                        const uint8_t* srcPixels = shmBase + sizeof(SharedFrameHeader);
                        if (static_cast<int>(hdr->width) == outW && static_cast<int>(hdr->height) == outH &&
                            hdr->data_len >= outBytes) {
                            std::memcpy(outPtr, srcPixels, outBytes);
                            copiedFromShm = true;
                        } else if (hdr->data_len >= static_cast<size_t>(hdr->width) * hdr->height * 2) {
                            // Nearest-neighbor resize in YUY2 macropixel pairs (2px = 4 bytes)
                            const int srcW = static_cast<int>(hdr->width);
                            const int srcH = static_cast<int>(hdr->height);
                            for (int y = 0; y < outH; ++y) {
                                int sy = (y * srcH) / outH;
                                const uint8_t* sRow = srcPixels + static_cast<size_t>(sy) * srcW * 2;
                                uint8_t* dRow = outPtr + static_cast<size_t>(y) * outW * 2;
                                for (int x = 0; x < outW; x += 2) {
                                    int sx = ((x * srcW) / outW) & ~1;
                                    std::memcpy(dRow + x * 2, sRow + sx * 2, 4);
                                }
                            }
                            copiedFromShm = true;
                        }
                    }
                    ReleaseMutex(hMutex);
                }

                if (!copiedFromShm) {
                    FillStandbyYuy2(outPtr, outW, outH, tick);
                }

                sample->SetActualDataLength(static_cast<long>(outBytes));
                REFERENCE_TIME start = frameTime;
                REFERENCE_TIME end = frameTime + frameDuration;
                sample->SetTime(&start, &end);
                sample->SetSyncPoint(TRUE);
                frameTime = end;

                if (memInputPin_) {
                    memInputPin_->Receive(sample);
                }
            }
            sample->Release();
        }

        ++tick;
        Sleep(sleepMs > 0 ? sleepMs : 33);
    }

    if (shmBase) UnmapViewOfFile(shmBase);
    if (hMap) CloseHandle(hMap);
    if (hMutex) CloseHandle(hMutex);
}

// ==================== IClassFactory & DLL Exports ====================
class CamCraftFactory final : public IClassFactory {
    std::atomic<LONG> refCount_{1};

public:
    CamCraftFactory() { g_dllRefCount.fetch_add(1); }
    ~CamCraftFactory() { g_dllRefCount.fetch_sub(1); }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (riid == IID_IUnknown || riid == IID_IClassFactory) {
            *ppv = static_cast<IClassFactory*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return refCount_.fetch_add(1) + 1; }
    ULONG STDMETHODCALLTYPE Release() override {
        LONG c = refCount_.fetch_sub(1) - 1;
        if (c == 0) delete this;
        return c;
    }

    HRESULT STDMETHODCALLTYPE CreateInstance(IUnknown* pUnkOuter, REFIID riid, void** ppv) override {
        if (pUnkOuter) return CLASS_E_NOAGGREGATION;
        auto* filter = new CamCraftFilter();
        HRESULT hr = filter->QueryInterface(riid, ppv);
        filter->Release();
        return hr;
    }

    HRESULT STDMETHODCALLTYPE LockServer(BOOL fLock) override {
        if (fLock) g_dllRefCount.fetch_add(1);
        else g_dllRefCount.fetch_sub(1);
        return S_OK;
    }
};

BOOL APIENTRY DllMain(HINSTANCE hModule, DWORD ul_reason_for_call, LPVOID) {
    if (ul_reason_for_call == DLL_PROCESS_ATTACH) {
        g_hModule = hModule;
        DisableThreadLibraryCalls(hModule);
    }
    return TRUE;
}

STDAPI DllCanUnloadNow() {
    return (g_dllRefCount.load() == 0) ? S_OK : S_FALSE;
}

STDAPI DllGetClassObject(REFCLSID rclsid, REFIID riid, LPVOID* ppv) {
    if (rclsid != CLSID_CamCraftVcam) return CLASS_E_CLASSNOTAVAILABLE;
    auto* factory = new CamCraftFactory();
    HRESULT hr = factory->QueryInterface(riid, ppv);
    factory->Release();
    return hr;
}

STDAPI DllRegisterServer() {
    wchar_t modulePath[MAX_PATH] = {};
    if (GetModuleFileNameW(g_hModule, modulePath, MAX_PATH) == 0) {
        return HRESULT_FROM_WIN32(GetLastError());
    }

    // 1. Register COM InprocServer32
    wchar_t keyPath[256] = {};
    wsprintfW(keyPath, L"CLSID\\%s", kClsidString);
    HKEY hKey = nullptr;
    if (RegCreateKeyExW(HKEY_CLASSES_ROOT, keyPath, 0, nullptr, 0, KEY_WRITE, nullptr, &hKey, nullptr) != ERROR_SUCCESS) {
        return E_ACCESSDENIED;
    }
    RegSetValueExW(hKey, nullptr, 0, REG_SZ, reinterpret_cast<const BYTE*>(kFriendlyName),
                   static_cast<DWORD>((wcslen(kFriendlyName) + 1) * sizeof(wchar_t)));

    HKEY hInproc = nullptr;
    if (RegCreateKeyExW(hKey, L"InprocServer32", 0, nullptr, 0, KEY_WRITE, nullptr, &hInproc, nullptr) == ERROR_SUCCESS) {
        RegSetValueExW(hInproc, nullptr, 0, REG_SZ, reinterpret_cast<const BYTE*>(modulePath),
                       static_cast<DWORD>((wcslen(modulePath) + 1) * sizeof(wchar_t)));
        const wchar_t* model = L"Both";
        RegSetValueExW(hInproc, L"ThreadingModel", 0, REG_SZ, reinterpret_cast<const BYTE*>(model),
                       static_cast<DWORD>((wcslen(model) + 1) * sizeof(wchar_t)));
        RegCloseKey(hInproc);
    }
    RegCloseKey(hKey);

    // 2. Register DirectShow Video Capture Source Filter
    HRESULT hrInit = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    IFilterMapper2* mapper = nullptr;
    HRESULT hr = CoCreateInstance(CLSID_FilterMapper2, nullptr, CLSCTX_INPROC_SERVER,
                                  IID_IFilterMapper2, reinterpret_cast<void**>(&mapper));
    if (SUCCEEDED(hr) && mapper) {
        REGPINTYPES pinTypes = {&MEDIATYPE_Video, &MEDIASUBTYPE_YUY2};
        REGFILTERPINS2 pin = {};
        pin.dwFlags = REG_PINFLAG_B_OUTPUT;
        pin.cInstances = 1;
        pin.nMediaTypes = 1;
        pin.lpMediaType = &pinTypes;
        pin.clsPinCategory = &PIN_CATEGORY_CAPTURE;

        REGFILTER2 rf2 = {};
        rf2.dwVersion = 2;
        rf2.dwMerit = MERIT_DO_NOT_USE;
        rf2.cPins2 = 1;
        rf2.rgPins2 = &pin;

        hr = mapper->RegisterFilter(CLSID_CamCraftVcam, kFriendlyName, nullptr,
                                    &CLSID_VideoInputDeviceCategory, kFriendlyName, &rf2);
        mapper->Release();
    }
    if (SUCCEEDED(hrInit)) CoUninitialize();
    return hr;
}

STDAPI DllUnregisterServer() {
    HRESULT hrInit = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    IFilterMapper2* mapper = nullptr;
    if (SUCCEEDED(CoCreateInstance(CLSID_FilterMapper2, nullptr, CLSCTX_INPROC_SERVER,
                                   IID_IFilterMapper2, reinterpret_cast<void**>(&mapper))) && mapper) {
        mapper->UnregisterFilter(&CLSID_VideoInputDeviceCategory, kFriendlyName, CLSID_CamCraftVcam);
        mapper->Release();
    }
    if (SUCCEEDED(hrInit)) CoUninitialize();

    wchar_t keyPath[256] = {};
    wsprintfW(keyPath, L"CLSID\\%s\\InprocServer32", kClsidString);
    RegDeleteKeyW(HKEY_CLASSES_ROOT, keyPath);
    wsprintfW(keyPath, L"CLSID\\%s", kClsidString);
    RegDeleteKeyW(HKEY_CLASSES_ROOT, keyPath);
    return S_OK;
}
