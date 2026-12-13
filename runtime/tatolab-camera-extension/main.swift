// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

// Tato Studio Camera: the CoreMediaIO Camera Extension behind VirtualCameraSink on macOS.
//
// Each device has two streams. The sink stream takes the YUY2 frames a VirtualCameraSink's
// helper process enqueues; the source stream is the camera every application sees, sending at
// the format the application chose. Each sent frame is the newest sink frame, scaled with its
// aspect kept, or black once no frame has arrived for a second.
//
// Tato Studio Camera, the first device, is always there. A VirtualCameraSink with a name of its
// own asks for a device carrying that name by setting `addDeviceProperty` on the first device;
// a device nothing has fed for `unfedDeviceRemovedAfter` is removed.

import CoreMedia
import CoreMediaIO
import CoreVideo
import Foundation
import IOKit.audio
import VideoToolbox
import os

/// The device and stream identities a client finds the camera by; the engine's
/// `coremediaio_virtual_camera` matches the device by this UID, and derives each added
/// device's UID from it and the device's name.
let tatoStudioCameraDeviceUUID = UUID(uuidString: "5A1C3E0B-7D2F-4B8E-9C61-3F0A2B7E4D19")!
let tatoStudioCameraSourceStreamUUID = UUID(uuidString: "0E6D2B71-4C93-4F58-A2D4-91B7C3E58F02")!
let tatoStudioCameraSinkStreamUUID = UUID(uuidString: "C4F81A26-93B5-4E07-8D1C-6A2E95B0F713")!

let tatoStudioCameraName = "Tato Studio Camera"

/// Set on Tato Studio Camera's device to a device UUID, a newline and a name, to add a device
/// carrying that name; selector `tsad`, the engine's `TATO_STUDIO_CAMERA_ADD_DEVICE_PROPERTY`.
let addDeviceProperty = CMIOExtensionProperty(rawValue: "4cc_tsad_glob_0000")

/// How long an added device stays once nothing feeds it, so a project that stops and plays
/// again finds its camera where applications left it.
let unfedDeviceRemovedAfter: DispatchTimeInterval = .seconds(30)

/// `uuid` with its last byte replaced, naming one of an added device's streams.
func streamUUID(of deviceUUID: UUID, lastByte: UInt8) -> UUID {
    var bytes = deviceUUID.uuid
    bytes.15 = lastByte
    return UUID(uuid: bytes)
}

/// Read with `log stream --predicate 'subsystem == "com.tatolab.runtime.camera"'`.
let cameraLog = Logger(subsystem: "com.tatolab.runtime.camera", category: "camera")

/// A sink frame older than this is no longer shown, and the camera turns black.
let sinkFrameShownForNanoseconds: UInt64 = 1_000_000_000

let framesPerSecond: Int32 = 30

/// The extents the camera offers applications, largest first.
let offeredExtents: [(width: Int32, height: Int32)] = [(1920, 1080), (1280, 720)]

func videoFormatDescription(codecType: CMVideoCodecType, width: Int32, height: Int32)
    -> CMFormatDescription
{
    var formatDescription: CMFormatDescription?
    let status = CMVideoFormatDescriptionCreate(
        allocator: kCFAllocatorDefault, codecType: codecType, width: width, height: height,
        extensions: nil, formatDescriptionOut: &formatDescription)
    guard status == noErr, let formatDescription else {
        fatalError("\(tatoStudioCameraName): no \(width)x\(height) format description: \(status)")
    }
    return formatDescription
}

func streamFormat(codecType: CMVideoCodecType, width: Int32, height: Int32)
    -> CMIOExtensionStreamFormat
{
    let frameDuration = CMTime(value: 1, timescale: framesPerSecond)
    return CMIOExtensionStreamFormat(
        formatDescription: videoFormatDescription(codecType: codecType, width: width, height: height),
        maxFrameDuration: frameDuration, minFrameDuration: frameDuration,
        validFrameDurations: nil)
}

func hostTimeNow() -> CMTime { CMClockGetTime(CMClockGetHostTimeClock()) }

func nanoseconds(of time: CMTime) -> UInt64 {
    UInt64(max(0, CMTimeConvertScale(time, timescale: 1_000_000_000, method: .default).value))
}

final class TatoStudioCameraDeviceSource: NSObject, CMIOExtensionDeviceSource {
    private(set) var device: CMIOExtensionDevice!
    private var sourceStreamSource: TatoStudioCameraSourceStreamSource!
    private var sinkStreamSource: TatoStudioCameraSinkStreamSource!

    /// Every field below is read and written on this queue only.
    private let queue = DispatchQueue(label: "com.tatolab.runtime.camera.device")
    private var sourceTimer: DispatchSourceTimer?
    private var sourcePixelBufferPool: CVPixelBufferPool?
    private var sourcePixelBufferPoolExtent: (width: Int32, height: Int32)?
    private var pixelTransferSession: VTPixelTransferSession?
    private var sinkTimer: DispatchSourceTimer?
    private var sinkClient: CMIOExtensionClient?
    private var sinkConsumeInFlight = false
    /// Counts sink stops, so a consume that finishes after a stop leaves no frame behind.
    private var sinkGeneration: UInt64 = 0
    private var newestSinkPicture: CVPixelBuffer?
    private var newestSinkPictureArrivalNanoseconds: UInt64 = 0

    /// Told a device UUID and name each time a client sets `addDeviceProperty`; only Tato
    /// Studio Camera's device offers the property.
    private let addDeviceRequested: ((UUID, String) -> Void)?
    /// Told each time nothing feeds this device any longer.
    var sinkReleased: (() -> Void)?

    init(
        localizedName: String, deviceID: UUID, sourceStreamID: UUID, sinkStreamID: UUID,
        addDeviceRequested: ((UUID, String) -> Void)?
    ) {
        self.addDeviceRequested = addDeviceRequested
        super.init()
        device = CMIOExtensionDevice(
            localizedName: localizedName, deviceID: deviceID,
            legacyDeviceID: nil, source: self)
        sourceStreamSource = TatoStudioCameraSourceStreamSource(
            localizedName: localizedName, streamID: sourceStreamID,
            formats: offeredExtents.map {
                streamFormat(
                    codecType: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, width: $0.width,
                    height: $0.height)
            },
            device: self)
        sinkStreamSource = TatoStudioCameraSinkStreamSource(
            localizedName: "\(localizedName) input", streamID: sinkStreamID,
            format: streamFormat(
                codecType: kCVPixelFormatType_422YpCbCr8_yuvs, width: offeredExtents[0].width,
                height: offeredExtents[0].height),
            device: self)
        do {
            try device.addStream(sourceStreamSource.stream)
            try device.addStream(sinkStreamSource.stream)
        } catch {
            fatalError("\(tatoStudioCameraName): a stream could not be added: \(error)")
        }
    }

    var availableProperties: Set<CMIOExtensionProperty> {
        addDeviceRequested == nil
            ? [.deviceTransportType, .deviceModel]
            : [.deviceTransportType, .deviceModel, addDeviceProperty]
    }

    /// Whether a client feeds this device now, or stopped feeding it less than
    /// `unfedDeviceRemovedAfter` ago and may start again.
    var isFedOrRecentlyFed: Bool { sinkStreamSource.isOwnedOrReleasedWithin(unfedDeviceRemovedAfter) }

    func deviceProperties(forProperties properties: Set<CMIOExtensionProperty>) throws
        -> CMIOExtensionDeviceProperties
    {
        let deviceProperties = CMIOExtensionDeviceProperties(dictionary: [:])
        if properties.contains(.deviceTransportType) {
            deviceProperties.transportType = kIOAudioDeviceTransportTypeVirtual
        }
        if properties.contains(.deviceModel) {
            deviceProperties.model = tatoStudioCameraName
        }
        if addDeviceRequested != nil, properties.contains(addDeviceProperty) {
            deviceProperties.setPropertyState(
                CMIOExtensionPropertyState(value: "" as NSString), forProperty: addDeviceProperty)
        }
        return deviceProperties
    }

    func setDeviceProperties(_ deviceProperties: CMIOExtensionDeviceProperties) throws {
        guard let addDeviceRequested,
            let request = deviceProperties.propertiesDictionary[addDeviceProperty]?.value
                as? String
        else { return }
        let parts = request.split(separator: "\n", maxSplits: 1).map(String.init)
        guard parts.count == 2, let deviceID = UUID(uuidString: parts[0]),
            deviceID != tatoStudioCameraDeviceUUID, !parts[1].isEmpty
        else {
            cameraLog.error("refused a malformed request to add a device")
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(kCMIOHardwareIllegalOperationError))
        }
        addDeviceRequested(deviceID, parts[1])
    }

    // MARK: The source stream, the camera applications see.

    func startSourceStream() {
        cameraLog.info("an application starts watching the camera")
        queue.async { [weak self] in
            guard let self else { return }
            self.sourceTimer?.cancel()
            let timer = DispatchSource.makeTimerSource(queue: self.queue)
            timer.schedule(
                deadline: .now(), repeating: .nanoseconds(1_000_000_000 / Int(framesPerSecond)),
                leeway: .milliseconds(1))
            timer.setEventHandler { [weak self] in self?.sendOneSourceFrame() }
            timer.resume()
            self.sourceTimer = timer
        }
    }

    func stopSourceStream() {
        queue.async {
            self.sourceTimer?.cancel()
            self.sourceTimer = nil
        }
    }

    private func sourcePixelBufferPool(width: Int32, height: Int32) -> CVPixelBufferPool? {
        if let pool = sourcePixelBufferPool, let extent = sourcePixelBufferPoolExtent,
            extent == (width, height)
        {
            return pool
        }
        let attributes: [CFString: Any] = [
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            kCVPixelBufferWidthKey: width,
            kCVPixelBufferHeightKey: height,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as [CFString: Any],
        ]
        var pool: CVPixelBufferPool?
        CVPixelBufferPoolCreate(kCFAllocatorDefault, nil, attributes as CFDictionary, &pool)
        sourcePixelBufferPool = pool
        sourcePixelBufferPoolExtent = (width, height)
        return pool
    }

    private func transferSession() -> VTPixelTransferSession? {
        if let session = pixelTransferSession { return session }
        var session: VTPixelTransferSession?
        guard VTPixelTransferSessionCreate(allocator: kCFAllocatorDefault, pixelTransferSessionOut: &session)
            == noErr, let session
        else { return nil }
        VTSessionSetProperty(
            session, key: kVTPixelTransferPropertyKey_ScalingMode,
            value: kVTScalingMode_Letterbox)
        pixelTransferSession = session
        return session
    }

    private func sendOneSourceFrame() {
        let extent = offeredExtents[sourceStreamSource.activeFormatIndex]
        guard let pool = sourcePixelBufferPool(width: extent.width, height: extent.height) else {
            return
        }
        var picture: CVPixelBuffer?
        guard CVPixelBufferPoolCreatePixelBuffer(kCFAllocatorDefault, pool, &picture) == kCVReturnSuccess,
            let picture
        else { return }
        let now = DispatchTime.now().uptimeNanoseconds
        if let sinkPicture = newestSinkPicture,
            now &- newestSinkPictureArrivalNanoseconds < sinkFrameShownForNanoseconds,
            let session = transferSession(),
            VTPixelTransferSessionTransferImage(session, from: sinkPicture, to: picture) == noErr
        {
            // The newest sink frame, scaled into the picture.
        } else {
            fillBlack(picture)
        }
        var formatDescription: CMFormatDescription?
        CMVideoFormatDescriptionCreateForImageBuffer(
            allocator: kCFAllocatorDefault, imageBuffer: picture,
            formatDescriptionOut: &formatDescription)
        guard let formatDescription else { return }
        let hostTime = hostTimeNow()
        var timing = CMSampleTimingInfo(
            duration: CMTime(value: 1, timescale: framesPerSecond),
            presentationTimeStamp: hostTime, decodeTimeStamp: .invalid)
        var sampleBuffer: CMSampleBuffer?
        CMSampleBufferCreateReadyWithImageBuffer(
            allocator: kCFAllocatorDefault, imageBuffer: picture,
            formatDescription: formatDescription, sampleTiming: &timing,
            sampleBufferOut: &sampleBuffer)
        guard let sampleBuffer else { return }
        sourceStreamSource.stream.send(
            sampleBuffer, discontinuity: [], hostTimeInNanoseconds: nanoseconds(of: hostTime))
    }

    private func fillBlack(_ picture: CVPixelBuffer) {
        CVPixelBufferLockBaseAddress(picture, [])
        defer { CVPixelBufferUnlockBaseAddress(picture, []) }
        // Video-range black: luma 16, both chroma 128.
        for (plane, value) in [(0, Int32(16)), (1, Int32(128))] {
            guard let base = CVPixelBufferGetBaseAddressOfPlane(picture, plane) else { continue }
            memset(
                base, value,
                CVPixelBufferGetBytesPerRowOfPlane(picture, plane)
                    * CVPixelBufferGetHeightOfPlane(picture, plane))
        }
    }

    // MARK: The sink stream, fed by VirtualCameraSink.

    /// A client that quit without stopping its sink stream no longer owns it.
    func clientDisconnected(_ client: CMIOExtensionClient) {
        if sinkStreamSource.releaseOwnership(heldBy: client) { stopSinkStream() }
    }

    func startSinkStream(client: CMIOExtensionClient) {
        cameraLog.info("the sink stream starts for client \(client.clientID, privacy: .public) (pid \(client.pid))")
        queue.async { [weak self] in
            guard let self else { return }
            self.sinkClient = client
            self.sinkTimer?.cancel()
            let timer = DispatchSource.makeTimerSource(queue: self.queue)
            timer.schedule(deadline: .now(), repeating: .milliseconds(5), leeway: .milliseconds(1))
            timer.setEventHandler { [weak self] in self?.consumeOneSinkFrame() }
            timer.resume()
            self.sinkTimer = timer
        }
    }

    func stopSinkStream() {
        queue.async {
            self.sinkTimer?.cancel()
            self.sinkTimer = nil
            self.sinkClient = nil
            self.newestSinkPicture = nil
            self.sinkGeneration &+= 1
            self.sinkReleased?()
        }
    }

    private func consumeOneSinkFrame() {
        guard let client = sinkClient, !sinkConsumeInFlight else { return }
        sinkConsumeInFlight = true
        let generation = sinkGeneration
        sinkStreamSource.stream.consumeSampleBuffer(from: client) {
            [weak self] sampleBuffer, sequenceNumber, _, hasMoreSampleBuffers, error in
            guard let self else { return }
            if let error {
                cameraLog.error("a sink frame could not be taken: \(error.localizedDescription, privacy: .public)")
            }
            self.queue.async {
                self.sinkConsumeInFlight = false
                guard generation == self.sinkGeneration else { return }
                if let sampleBuffer, let sinkPicture = CMSampleBufferGetImageBuffer(sampleBuffer) {
                    self.newestSinkPicture = sinkPicture
                    self.newestSinkPictureArrivalNanoseconds = DispatchTime.now().uptimeNanoseconds
                    self.sinkStreamSource.stream.notifyScheduledOutputChanged(
                        CMIOExtensionScheduledOutput(
                            sequenceNumber: sequenceNumber,
                            hostTimeInNanoseconds: nanoseconds(of: hostTimeNow())))
                }
                if hasMoreSampleBuffers { self.consumeOneSinkFrame() }
            }
        }
    }
}

final class TatoStudioCameraSourceStreamSource: NSObject, CMIOExtensionStreamSource {
    private(set) var stream: CMIOExtensionStream!
    let formats: [CMIOExtensionStreamFormat]
    private unowned let deviceSource: TatoStudioCameraDeviceSource
    private let activeFormatIndexLock = NSLock()
    private var activeFormatIndexValue = 0

    var activeFormatIndex: Int {
        activeFormatIndexLock.lock()
        defer { activeFormatIndexLock.unlock() }
        return activeFormatIndexValue
    }

    init(
        localizedName: String, streamID: UUID, formats: [CMIOExtensionStreamFormat],
        device: TatoStudioCameraDeviceSource
    ) {
        self.formats = formats
        self.deviceSource = device
        super.init()
        stream = CMIOExtensionStream(
            localizedName: localizedName, streamID: streamID, direction: .source,
            clockType: .hostTime, source: self)
    }

    var availableProperties: Set<CMIOExtensionProperty> {
        [.streamActiveFormatIndex, .streamFrameDuration]
    }

    func streamProperties(forProperties properties: Set<CMIOExtensionProperty>) throws
        -> CMIOExtensionStreamProperties
    {
        let streamProperties = CMIOExtensionStreamProperties(dictionary: [:])
        if properties.contains(.streamActiveFormatIndex) {
            streamProperties.activeFormatIndex = activeFormatIndex
        }
        if properties.contains(.streamFrameDuration) {
            streamProperties.frameDuration = CMTime(value: 1, timescale: framesPerSecond)
        }
        return streamProperties
    }

    func setStreamProperties(_ streamProperties: CMIOExtensionStreamProperties) throws {
        if let index = streamProperties.activeFormatIndex, formats.indices.contains(index) {
            activeFormatIndexLock.lock()
            activeFormatIndexValue = index
            activeFormatIndexLock.unlock()
        }
    }

    func authorizedToStartStream(for client: CMIOExtensionClient) -> Bool { true }

    func startStream() throws { deviceSource.startSourceStream() }

    func stopStream() throws { deviceSource.stopSourceStream() }
}

final class TatoStudioCameraSinkStreamSource: NSObject, CMIOExtensionStreamSource {
    private(set) var stream: CMIOExtensionStream!
    let formats: [CMIOExtensionStreamFormat]
    private unowned let deviceSource: TatoStudioCameraDeviceSource
    // One client feeds the camera at a time: the first client authorized owns
    // the sink until the stream stops, and any other is refused meanwhile, so
    // a second VirtualCameraSink cannot cut off the first one's picture.
    // Guarded by `ownershipLock`, since CoreMediaIO calls in on its own queue.
    private let ownershipLock = NSLock()
    private var owningClient: CMIOExtensionClient?
    private var releasedAt: DispatchTime?

    /// Whether a client owns the sink, or the last owner released it less than
    /// `interval` ago; read under the same lock that releases it.
    func isOwnedOrReleasedWithin(_ interval: DispatchTimeInterval) -> Bool {
        ownershipLock.lock()
        defer { ownershipLock.unlock() }
        if owningClient != nil { return true }
        guard let releasedAt else { return false }
        return releasedAt + interval > .now()
    }

    init(
        localizedName: String, streamID: UUID, format: CMIOExtensionStreamFormat,
        device: TatoStudioCameraDeviceSource
    ) {
        self.formats = [format]
        self.deviceSource = device
        super.init()
        stream = CMIOExtensionStream(
            localizedName: localizedName, streamID: streamID, direction: .sink,
            clockType: .hostTime, source: self)
    }

    var availableProperties: Set<CMIOExtensionProperty> {
        [
            .streamActiveFormatIndex, .streamFrameDuration, .streamSinkBufferQueueSize,
            .streamSinkBuffersRequiredForStartup, .streamSinkBufferUnderrunCount,
            .streamSinkEndOfData,
        ]
    }

    func streamProperties(forProperties properties: Set<CMIOExtensionProperty>) throws
        -> CMIOExtensionStreamProperties
    {
        let streamProperties = CMIOExtensionStreamProperties(dictionary: [:])
        if properties.contains(.streamActiveFormatIndex) {
            streamProperties.activeFormatIndex = 0
        }
        if properties.contains(.streamFrameDuration) {
            streamProperties.frameDuration = CMTime(value: 1, timescale: framesPerSecond)
        }
        if properties.contains(.streamSinkBufferQueueSize) {
            streamProperties.sinkBufferQueueSize = 1
        }
        if properties.contains(.streamSinkBuffersRequiredForStartup) {
            streamProperties.sinkBuffersRequiredForStartup = 1
        }
        return streamProperties
    }

    func setStreamProperties(_ streamProperties: CMIOExtensionStreamProperties) throws {}

    func authorizedToStartStream(for client: CMIOExtensionClient) -> Bool {
        ownershipLock.lock()
        defer { ownershipLock.unlock() }
        if let owner = owningClient {
            if owner.clientID != client.clientID {
                cameraLog.notice("refused client \(client.clientID, privacy: .public) (pid \(client.pid)): pid \(owner.pid) feeds the camera")
                return false
            }
            return true
        }
        owningClient = client
        return true
    }

    func startStream() throws {
        ownershipLock.lock()
        let owner = owningClient
        ownershipLock.unlock()
        guard let owner else { return }
        deviceSource.startSinkStream(client: owner)
    }

    /// Release the sink if `client` owns it; `true` when it did.
    func releaseOwnership(heldBy client: CMIOExtensionClient) -> Bool {
        ownershipLock.lock()
        defer { ownershipLock.unlock() }
        guard owningClient?.clientID == client.clientID else { return false }
        owningClient = nil
        releasedAt = .now()
        return true
    }

    func stopStream() throws {
        ownershipLock.lock()
        if owningClient != nil { releasedAt = .now() }
        owningClient = nil
        ownershipLock.unlock()
        deviceSource.stopSinkStream()
    }
}

final class TatoStudioCameraProviderSource: NSObject, CMIOExtensionProviderSource {
    private(set) var provider: CMIOExtensionProvider!
    private var deviceSource: TatoStudioCameraDeviceSource!

    /// Every field below is read and written on this queue only.
    private let addedDevicesQueue = DispatchQueue(label: "com.tatolab.runtime.camera.added-devices")
    private var addedDeviceSources: [UUID: TatoStudioCameraDeviceSource] = [:]
    /// When each added device was last asked for, so one asked for again stays;
    /// its sink keeps when it last stopped.
    private var addedDeviceLastWanted: [UUID: DispatchTime] = [:]

    init(clientQueue: DispatchQueue?) {
        super.init()
        provider = CMIOExtensionProvider(source: self, clientQueue: clientQueue)
        deviceSource = TatoStudioCameraDeviceSource(
            localizedName: tatoStudioCameraName, deviceID: tatoStudioCameraDeviceUUID,
            sourceStreamID: tatoStudioCameraSourceStreamUUID,
            sinkStreamID: tatoStudioCameraSinkStreamUUID,
            addDeviceRequested: { [weak self] deviceID, name in
                self?.addDevice(deviceID: deviceID, name: name)
            })
        do {
            try provider.addDevice(deviceSource.device)
        } catch {
            fatalError("\(tatoStudioCameraName): the device could not be added: \(error)")
        }
    }

    private func addDevice(deviceID: UUID, name: String) {
        addedDevicesQueue.async { [weak self] in
            guard let self else { return }
            self.addedDeviceLastWanted[deviceID] = .now()
            // A device asked for and never fed goes too.
            defer { self.removeDeviceUnlessFed(deviceID: deviceID) }
            guard self.addedDeviceSources[deviceID] == nil else { return }
            let addedDeviceSource = TatoStudioCameraDeviceSource(
                localizedName: name, deviceID: deviceID,
                sourceStreamID: streamUUID(of: deviceID, lastByte: 0x01),
                sinkStreamID: streamUUID(of: deviceID, lastByte: 0x02),
                addDeviceRequested: nil)
            addedDeviceSource.sinkReleased = { [weak self] in
                self?.removeDeviceUnlessFed(deviceID: deviceID)
            }
            do {
                try self.provider.addDevice(addedDeviceSource.device)
            } catch {
                cameraLog.error("the device \(name, privacy: .public) could not be added: \(error.localizedDescription, privacy: .public)")
                return
            }
            self.addedDeviceSources[deviceID] = addedDeviceSource
            cameraLog.info("added the device \(name, privacy: .public)")
        }
    }

    private func removeDeviceUnlessFed(deviceID: UUID) {
        addedDevicesQueue.asyncAfter(deadline: .now() + unfedDeviceRemovedAfter) { [weak self] in
            guard let self, let addedDeviceSource = self.addedDeviceSources[deviceID],
                !addedDeviceSource.isFedOrRecentlyFed
            else { return }
            if let lastWanted = self.addedDeviceLastWanted[deviceID],
                lastWanted + unfedDeviceRemovedAfter > .now()
            {
                return
            }
            do {
                try self.provider.removeDevice(addedDeviceSource.device)
            } catch {
                cameraLog.error("an unfed device could not be removed: \(error.localizedDescription, privacy: .public)")
                return
            }
            self.addedDeviceSources[deviceID] = nil
            self.addedDeviceLastWanted[deviceID] = nil
            cameraLog.info("removed the unfed device \(addedDeviceSource.device.localizedName, privacy: .public)")
        }
    }

    func connect(to client: CMIOExtensionClient) throws {}

    func disconnect(from client: CMIOExtensionClient) {
        deviceSource.clientDisconnected(client)
        addedDevicesQueue.async { [weak self] in
            guard let self else { return }
            for addedDeviceSource in self.addedDeviceSources.values {
                addedDeviceSource.clientDisconnected(client)
            }
        }
    }

    var availableProperties: Set<CMIOExtensionProperty> { [.providerManufacturer] }

    func providerProperties(forProperties properties: Set<CMIOExtensionProperty>) throws
        -> CMIOExtensionProviderProperties
    {
        let providerProperties = CMIOExtensionProviderProperties(dictionary: [:])
        if properties.contains(.providerManufacturer) {
            providerProperties.manufacturer = "Tatolab"
        }
        return providerProperties
    }

    func setProviderProperties(_ providerProperties: CMIOExtensionProviderProperties) throws {}
}

let providerSource = TatoStudioCameraProviderSource(clientQueue: nil)
CMIOExtensionProvider.startService(provider: providerSource.provider)
CFRunLoopRun()
