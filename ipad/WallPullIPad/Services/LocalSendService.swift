import AVFoundation
import CryptoKit
import Darwin
import Foundation
import UIKit

private func handleLanServerTrust(
    challenge: URLAuthenticationChallenge,
    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
) {
    if challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
       let trust = challenge.protectionSpace.serverTrust { completionHandler(.useCredential, URLCredential(trust: trust)) }
    else { completionHandler(.performDefaultHandling, nil) }
}

private func makeLanURLSession(reqTimeout: TimeInterval, resTimeout: TimeInterval, maxPerHost: Int? = nil, delegate: URLSessionDelegate) -> URLSession {
    let cfg = URLSessionConfiguration.default
    cfg.connectionProxyDictionary = [:]; cfg.timeoutIntervalForRequest = reqTimeout; cfg.timeoutIntervalForResource = resTimeout
    if let maxPerHost { cfg.httpMaximumConnectionsPerHost = maxPerHost; cfg.waitsForConnectivity = false }
    return URLSession(configuration: cfg, delegate: delegate, delegateQueue: nil)
}

final class LocalSendInsecureLanDelegate: NSObject, URLSessionDelegate {
    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge, completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        handleLanServerTrust(challenge: challenge, completionHandler: completionHandler)
    }
}

private extension LocalSendPeer {
    var endpointKey: String { "\(scheme)://\(ip):\(port)" }

    init(info: LocalSendDeviceInfo, ip: String, fallbackPort: Int = LocalSendService.wallpullDefaultPort, schemeOverride: String? = nil, defaultScheme: String = "https") {
        let proto = (info.protocolName ?? defaultScheme).lowercased()
        self.init(
            fingerprint: info.fingerprint, alias: info.alias, deviceModel: info.deviceModel, deviceType: info.deviceType,
            ip: ip, port: info.port ?? fallbackPort, scheme: schemeOverride ?? (proto == "http" ? "http" : "https"),
            supportsWallPullCatalog: info.download ?? false, lastSeen: Date()
        )
    }
}

/// Weak-proxy delegate eliminates URLSession->delegate retain cycles so `deinit` cleanly invalidates the session.
final class StreamingDownloadCoordinator: @unchecked Sendable {
    private final class DelegateProxy: NSObject, URLSessionDownloadDelegate {
        weak var owner: StreamingDownloadCoordinator?
        func urlSession(_ s: URLSession, didReceive c: URLAuthenticationChallenge, completionHandler h: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) { handleLanServerTrust(challenge: c, completionHandler: h) }
        func urlSession(_ s: URLSession, downloadTask t: URLSessionDownloadTask, didWriteData _: Int64, totalBytesWritten w: Int64, totalBytesExpectedToWrite e: Int64) { owner?.handleProgress(task: t, totalWritten: w, totalExpected: e) }
        func urlSession(_ s: URLSession, downloadTask t: URLSessionDownloadTask, didFinishDownloadingTo loc: URL) { owner?.handleDownloaded(task: t, location: loc) }
        func urlSession(_ s: URLSession, task t: URLSessionTask, didCompleteWithError err: Error?) { owner?.handleCompleted(task: t, error: err) }
    }

    private final class CancelFlag: @unchecked Sendable { var started = false, cancelled = false, finished = false }

    private struct TaskRecord {
        var onBytes: @Sendable (Int64, Int64) -> Void
        var continuation: CheckedContinuation<(URL, HTTPURLResponse), Error>
        var flag: CancelFlag
        var movedTempURL: URL?; var moveError: Error?; var lastProgressUptime: TimeInterval = 0
    }

    private let lock = NSLock()
    private var isInvalidated = false
    private var records: [ObjectIdentifier: TaskRecord] = [:]
    private var tasksByID: [ObjectIdentifier: URLSessionDownloadTask] = [:]
    private var session: URLSession?

    init() {
        let proxy = DelegateProxy(); proxy.owner = self
        session = makeLanURLSession(reqTimeout: 210, resTimeout: 0, maxPerHost: 6, delegate: proxy)
    }
    deinit { invalidate() }

    func invalidate() {
        let (drainedSession, drainedTasks, drainedRecords) = lock.locked { () -> (URLSession?, [URLSessionDownloadTask], [TaskRecord]) in
            isInvalidated = true
            let s = session; session = nil
            let tasks = Array(tasksByID.values); tasksByID.removeAll()
            let recs = Array(records.values); records.removeAll()
            for r in recs { r.flag.finished = true }
            return (s, tasks, recs)
        }
        drainedTasks.forEach { $0.cancel() }
        drainedSession?.invalidateAndCancel()
        for rec in drainedRecords {
            if let tmp = rec.movedTempURL { try? FileManager.default.removeItem(at: tmp) }
            rec.continuation.resume(throwing: CancellationError())
        }
    }

    func download(request: URLRequest, onBytes: @escaping @Sendable (Int64, Int64) -> Void) async throws -> (URL, HTTPURLResponse) {
        try Task.checkCancellation()
        guard let activeSession = lock.locked({ isInvalidated ? nil : session }) else { throw CancellationError() }
        let task = activeSession.downloadTask(with: request), key = ObjectIdentifier(task), flag = CancelFlag()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { cont in
                let started = lock.locked { () -> Bool in
                    if isInvalidated || flag.cancelled { return false }
                    flag.started = true; records[key] = TaskRecord(onBytes: onBytes, continuation: cont, flag: flag); tasksByID[key] = task; return true
                }
                if started { task.resume() } else { task.cancel(); cont.resume(throwing: CancellationError()) }
            }
        } onCancel: {
            let liveTask: URLSessionDownloadTask? = lock.locked {
                if flag.finished || flag.cancelled { return nil }
                flag.cancelled = true; return flag.started ? tasksByID[key] : task
            }
            liveTask?.cancel()
        }
    }

    func cancelAll() { lock.locked { Array(tasksByID.values) }.forEach { $0.cancel() } }

    private func handleProgress(task: URLSessionDownloadTask, totalWritten: Int64, totalExpected: Int64) {
        let key = ObjectIdentifier(task), now = ProcessInfo.processInfo.systemUptime
        let cb: (@Sendable (Int64, Int64) -> Void)? = lock.locked {
            guard var rec = records[key], (totalExpected > 0 && totalWritten >= totalExpected) || (now - rec.lastProgressUptime >= 0.12) else { return nil }
            rec.lastProgressUptime = now; records[key] = rec; return rec.onBytes
        }
        cb?(totalWritten, totalExpected)
    }

    private func handleDownloaded(task: URLSessionDownloadTask, location: URL) {
        let key = ObjectIdentifier(task), dst = FileManager.default.temporaryDirectory.appendingPathComponent("ls_dl_\(UUID().uuidString).part")
        var moved: URL?, moveErr: Error?
        do { try? FileManager.default.removeItem(at: dst); try FileManager.default.moveItem(at: location, to: dst); moved = dst } catch { moveErr = error }
        let stored = lock.locked { () -> Bool in
            guard records[key] != nil else { return false }
            records[key]?.movedTempURL = moved; records[key]?.moveError = moveErr; return true
        }
        if !stored, let moved { try? FileManager.default.removeItem(at: moved) }
    }

    private func handleCompleted(task: URLSessionTask, error: Error?) {
        let key = ObjectIdentifier(task)
        guard let rec = lock.locked({ () -> TaskRecord? in
            tasksByID.removeValue(forKey: key)
            guard let r = records.removeValue(forKey: key) else { return nil }
            r.flag.finished = true; return r
        }) else { return }
        if let err = error ?? rec.moveError {
            if let m = rec.movedTempURL { try? FileManager.default.removeItem(at: m) }
            rec.continuation.resume(throwing: err); return
        }
        guard let http = task.response as? HTTPURLResponse, let fileURL = rec.movedTempURL else {
            if let m = rec.movedTempURL { try? FileManager.default.removeItem(at: m) }
            rec.continuation.resume(throwing: URLError(.badServerResponse)); return
        }
        rec.continuation.resume(returning: (fileURL, http))
    }
}

final class LocalSendRuntimeState: @unchecked Sendable {
    enum PairPinCheckResult { case ok, invalidPin, rateLimited }

    struct SessionItem {
        let fileName, fileType, token, target, kind: String
        let expectedSize: Int64?
        let expectedSha256, title, remoteID, contentRating: String?
        let hasSceneLayers: Bool
    }
    struct UploadSession { let senderAlias: String; var files: [String: SessionItem]; let createdAt: Date }

    private let lock = NSLock()
    let fingerprint: String
    private var stopFlag = false
    private var httpFD: Int32 = -1, udpFD: Int32 = -1
    private var alias: String, port: Int = LocalSendService.wallpullDefaultPort, pairPin: String
    private var sessions: [String: UploadSession] = [:]
    private var trustedPeers: [String: TrustedLanPeerRecord] = [:]
    private var fingerprintAliases: [String: String] = [:]
    private var pairFailuresByIP: [String: [Date]] = [:]

    init(fingerprint: String, alias: String, pairPin: String, trustedPeers: [TrustedLanPeerRecord]) {
        self.fingerprint = fingerprint; self.alias = alias; self.pairPin = pairPin
        for rec in trustedPeers { self.trustedPeers[rec.fingerprint] = rec }
    }

    private static func constantTimeEqual(_ a: String, _ b: String) -> Bool {
        let aB = Array(a.utf8), bB = Array(b.utf8)
        return aB.count == bB.count && zip(aB, bB).reduce(UInt8(0)) { $0 | ($1.0 ^ $1.1) } == 0
    }

    func updatePairPin(_ nextPin: String) { lock.locked { pairPin = nextPin } }
    func updateAlias(_ raw: String) { lock.locked { alias = raw.nilIfBlank ?? "WallPull iPad" } }
    func clearTrustedPeers() { lock.locked { trustedPeers.removeAll(); fingerprintAliases.removeAll() } }
    func isTrustedFingerprint(_ fp: String) -> Bool { outgoingToken(for: fp) != nil }

    func verifyPairPin(remoteIP: String, pin: String) -> PairPinCheckResult {
        let now = Date(), cutoff = now.addingTimeInterval(-60), trimmed = pin.trimmed
        return lock.locked {
            var history = (pairFailuresByIP[remoteIP] ?? []).filter { $0 >= cutoff }
            if history.count >= 8 { pairFailuresByIP[remoteIP] = history; return .rateLimited }
            if !pairPin.isEmpty && Self.constantTimeEqual(trimmed, pairPin) { pairFailuresByIP.removeValue(forKey: remoteIP); return .ok }
            history.append(now); pairFailuresByIP[remoteIP] = history; return .invalidPin
        }
    }

    func upsertTrustedPeer(_ record: TrustedLanPeerRecord, alternateFingerprint: String? = nil) -> [TrustedLanPeerRecord] {
        lock.locked {
            trustedPeers[record.fingerprint] = record
            if let alt = alternateFingerprint?.nilIfBlank, alt != record.fingerprint { fingerprintAliases[alt] = record.fingerprint }
            return Array(trustedPeers.values).sorted { $0.alias < $1.alias }
        }
    }

    func isAuthorizedRequest(headers: [String: String], query: [String: String]) -> Bool {
        guard let raw = (headers["x-wallpull-token"] ?? query["authToken"])?.nilIfBlank else { return false }
        return lock.locked { Array(trustedPeers.values) }.contains { Self.constantTimeEqual($0.incomingToken, raw) }
    }

    func outgoingToken(for fp: String) -> String? {
        lock.locked { trustedPeers[fp]?.outgoingToken ?? fingerprintAliases[fp].flatMap { trustedPeers[$0]?.outgoingToken } }
    }

    func clearOutgoingToken(for fp: String) -> [TrustedLanPeerRecord] {
        lock.locked {
            let target = fingerprintAliases[fp] ?? fp
            trustedPeers.removeValue(forKey: target)
            fingerprintAliases = fingerprintAliases.filter { $0.key != fp && $0.value != target }
            return Array(trustedPeers.values).sorted { $0.alias < $1.alias }
        }
    }

    private func isOpenFD(_ fd: Int32) -> Bool { fd >= 0 && Darwin.fcntl(fd, F_GETFD) != -1 }
    private func replaceFD(_ kp: ReferenceWritableKeyPath<LocalSendRuntimeState, Int32>, with fd: Int32, port nextPort: Int? = nil) {
        let old = lock.locked { () -> Int32 in
            let prev = self[keyPath: kp]; self[keyPath: kp] = fd
            if let nextPort { self.port = nextPort }
            return prev != fd ? prev : -1
        }
        if old >= 0 { Darwin.close(old) }
    }

    var isStopped: Bool { lock.locked { stopFlag } }
    var isHTTPBound: Bool { isOpenFD(lock.locked { httpFD }) }
    var isUDPBound: Bool { isOpenFD(lock.locked { udpFD }) }
    func isCurrentUDPFD(_ fd: Int32) -> Bool { lock.locked { udpFD == fd } }
    func setUDPFD(_ fd: Int32) { replaceFD(\.udpFD, with: fd) }
    func closeUDP() { replaceFD(\.udpFD, with: -1) }
    func takeUDPFDIfMatches(_ fd: Int32) -> Bool { lock.locked { if udpFD == fd { udpFD = -1; return true }; return false } }
    func setHTTP(_ fd: Int32, port: Int) { replaceFD(\.httpFD, with: fd, port: port) }
    func takeHTTPFDIfMatches(_ fd: Int32) -> Bool { lock.locked { if httpFD == fd { httpFD = -1; return true }; return false } }

    func stopSockets() {
        let (h, u) = lock.locked { stopFlag = true; let pair = (httpFD, udpFD); httpFD = -1; udpFD = -1; return pair }
        if h >= 0 { Darwin.shutdown(h, SHUT_RDWR); Darwin.close(h) }
        if u >= 0 { Darwin.close(u) }
    }

    func deviceInfo(announce: Bool? = nil) -> LocalSendDeviceInfo {
        let (a, p) = lock.locked { (alias, port) }
        return LocalSendDeviceInfo(
            alias: a, version: "2.1", deviceModel: "WallPull iPad", deviceType: "mobile",
            fingerprint: fingerprint, port: p, protocolName: "http",
            download: false, announce: announce, wallpullChannel: LocalSendService.wallpullChannelID
        )
    }
    func deviceInfoData(announce: Bool? = nil) -> Data? { try? JSONEncoder().encode(deviceInfo(announce: announce)) }
    func deviceInfoJSON() -> Any? { deviceInfoData().flatMap { try? JSONSerialization.jsonObject(with: $0) } }

    func createSession(id: String, session: UploadSession) { lock.locked { sessions[id] = session } }
    func session(for id: String) -> UploadSession? { lock.locked { sessions[id] } }
    func removeSession(id: String) { lock.locked { _ = sessions.removeValue(forKey: id) } }
    func completeSessionFile(id: String, fileId: String) {
        lock.locked {
            if var sess = sessions[id] {
                sess.files.removeValue(forKey: fileId)
                if sess.files.isEmpty { sessions.removeValue(forKey: id) } else { sessions[id] = sess }
            }
        }
    }
    func pruneExpiredSessions(maxAge: TimeInterval = 1800) {
        let cutoff = Date().addingTimeInterval(-maxAge)
        lock.locked { sessions = sessions.filter { $0.value.createdAt >= cutoff } }
    }
}

@MainActor
final class LocalSendTransferState: ObservableObject {
    @Published var transferProgress: TransferProgressState? = nil
    @Published var canCancelTransfer = false
}

// MARK: - POSIX Socket & HTTP Wire Helpers
private enum LanSocketIO {
    private static let addrSize = socklen_t(MemoryLayout<sockaddr_in>.size)
    private static let reasons: [Int: String] = [
        200: "OK", 204: "No Content", 400: "Bad Request", 401: "Unauthorized", 403: "Forbidden",
        404: "Not Found", 411: "Length Required", 413: "Payload Too Large",
        422: "Unprocessable Entity", 429: "Too Many Requests", 500: "Internal Error",
        503: "Service Unavailable", 504: "Gateway Timeout",
    ]

    static func makeAddr(port: Int, ip: String? = nil) -> sockaddr_in {
        var addr = sockaddr_in()
        addr.sin_family = sa_family_t(AF_INET); addr.sin_port = UInt16(port).bigEndian
        if let ip { inet_pton(AF_INET, ip, &addr.sin_addr) } else { addr.sin_addr = in_addr(s_addr: INADDR_ANY.bigEndian) }
        return addr
    }

    static func withSockAddr<T>(_ addr: inout sockaddr_in, _ body: (UnsafePointer<sockaddr>, socklen_t) -> T) -> T {
        withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { body($0, addrSize) } }
    }

    static func withMutSockAddr<T>(_ addr: inout sockaddr_in, _ body: (UnsafeMutablePointer<sockaddr>, inout socklen_t) -> T) -> T {
        var len = addrSize
        return withUnsafeMutablePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { body($0, &len) } }
    }

    static func setIntOpt(_ fd: Int32, level: Int32, name: Int32, value: Int32 = 1) {
        var v = value; setsockopt(fd, level, name, &v, socklen_t(MemoryLayout<Int32>.size))
    }

    static func bind(_ fd: Int32, port: Int) -> Bool {
        var addr = makeAddr(port: port)
        return withSockAddr(&addr) { Darwin.bind(fd, $0, $1) == 0 }
    }

    static func ipString(from addr: in_addr) -> String {
        var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN)), copy = addr
        inet_ntop(AF_INET, &copy, &buf, socklen_t(INET_ADDRSTRLEN))
        return String(cString: buf)
    }

    static func writeAll(fd: Int32, ptr: UnsafeRawPointer, count: Int) -> Bool {
        var sent = 0
        while sent < count {
            let n = Darwin.write(fd, ptr.advanced(by: sent), count - sent)
            if n < 0 { if Darwin.errno == EINTR { continue }; return false }
            if n == 0 { return false }
            sent += n
        }
        return true
    }

    static func sendHTTP(fd: Int32, status: Int = 200, contentType: String = "text/plain", body: Data = Data()) {
        var payload = Data("HTTP/1.1 \(status) \(reasons[status] ?? "OK")\r\nContent-Type: \(contentType)\r\nContent-Length: \(body.count)\r\nConnection: close\r\n\r\n".utf8)
        payload.append(body)
        payload.withUnsafeBytes { ptr in
            guard let base = ptr.baseAddress else { return }
            var sent = 0
            while sent < payload.count {
                let n = Darwin.send(fd, base.advanced(by: sent), payload.count - sent, 0)
                if n <= 0 { break }; sent += n
            }
        }
    }

    static func sendJSON(fd: Int32, status: Int = 200, object: [String: Any]) {
        sendHTTP(fd: fd, status: status, contentType: "application/json", body: (try? JSONSerialization.data(withJSONObject: object)) ?? Data("{}".utf8))
    }
    static func sendErr(fd: Int32, _ status: Int, _ message: String, code: String? = nil) {
        var obj: [String: Any] = ["message": message]; if let code { obj["code"] = code }
        sendJSON(fd: fd, status: status, object: obj)
    }
    static func sendUnauthorized(fd: Int32) { sendErr(fd: fd, 401, "设备尚未配对，请先输入配对码", code: "PAIRING_REQUIRED") }
    static func sendDeviceInfo(fd: Int32, _ data: Data?) { if let data { sendHTTP(fd: fd, contentType: "application/json", body: data) } }
    static func readJSON(fd: Int32, head: HTTPHead, maxBytes: Int) -> [String: Any]? {
        readBody(fd: fd, head: head, maxBytes: maxBytes).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
    }

    static func parseQuery(_ raw: String) -> [String: String] {
        var out: [String: String] = [:]
        for pair in raw.split(separator: "&", omittingEmptySubsequences: true) {
            let kv = pair.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false)
            guard let rawK = kv.first, !rawK.isEmpty else { continue }
            out[String(rawK).removingPercentEncoding ?? String(rawK)] = kv.count > 1 ? (String(kv[1]).removingPercentEncoding ?? String(kv[1])) : ""
        }
        return out
    }

    struct HTTPHead {
        let method, path: String
        let query, headers: [String: String]
        let contentLength: Int64?
        let isChunked, invalidContentLength: Bool
        let leftover: Data
    }

    static func readHTTPHead(fd: Int32) -> HTTPHead? {
        var headerData = Data(), chunk = [UInt8](repeating: 0, count: 4096), sepRange: Range<Data.Index>?
        let sep = Data([13, 10, 13, 10])
        while headerData.count < 65536 {
            let n = Darwin.recv(fd, &chunk, chunk.count, 0)
            if n <= 0 { return nil }
            headerData.append(contentsOf: chunk[0..<n])
            if let r = headerData.range(of: sep) { sepRange = r; break }
        }
        guard let r = sepRange, let headerText = String(data: headerData[..<r.lowerBound], encoding: .utf8) else { return nil }
        let lines = headerText.components(separatedBy: "\r\n"), reqParts = (lines.first ?? "").split(separator: " ")
        guard reqParts.count >= 2 else { return nil }
        let splitTarget = String(reqParts[1]).split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false)
        guard let pathPart = splitTarget.first, !pathPart.isEmpty else { return nil }
        var headers: [String: String] = [:]
        for line in lines.dropFirst() {
            if let idx = line.firstIndex(of: ":") {
                headers[line[..<idx].trimmingCharacters(in: .whitespaces).lowercased()] = line[line.index(after: idx)...].trimmingCharacters(in: .whitespaces)
            }
        }
        var contentLen: Int64?, invalidCL = false
        if let rawCL = headers["content-length"] {
            if let parsed = Int64(rawCL.trimmed), parsed >= 0 { contentLen = parsed } else { invalidCL = true }
        }
        return HTTPHead(
            method: String(reqParts[0]).uppercased(), path: String(pathPart),
            query: parseQuery(splitTarget.count > 1 ? String(splitTarget[1]) : ""), headers: headers,
            contentLength: contentLen, isChunked: (headers["transfer-encoding"] ?? "").lowercased().contains("chunked"),
            invalidContentLength: invalidCL, leftover: Data(headerData[r.upperBound...])
        )
    }

    static func consumeChunked(fd: Int32, leftover: Data, maxBytes: Int64?, onChunk: (UnsafeRawBufferPointer) -> Bool) -> Bool {
        var buf = leftover, total: Int64 = 0, recvBuf = [UInt8](repeating: 0, count: 65536)
        let crlf = Data([0x0D, 0x0A])
        func readMore() -> Bool {
            let n = Darwin.recv(fd, &recvBuf, recvBuf.count, 0)
            if n <= 0 { return false }
            buf.append(contentsOf: recvBuf[0..<n]); return true
        }
        while true {
            var crlfRange: Range<Data.Index>?
            while true {
                if let found = buf.range(of: crlf) { crlfRange = found; break }
                if buf.count > 1024 || !readMore() { return false }
            }
            guard let r = crlfRange else { return false }
            let lineData = buf[buf.startIndex..<r.lowerBound]
            buf.removeSubrange(buf.startIndex..<r.upperBound)
            guard let lineStr = String(data: lineData, encoding: .utf8) else { return false }
            let sizeTok = (lineStr.split(separator: ";", maxSplits: 1).first.map(String.init) ?? lineStr).trimmed
            guard let chunkSize = Int(sizeTok, radix: 16), chunkSize >= 0 else { return false }
            if chunkSize == 0 { return true }
            if let maxBytes, total + Int64(chunkSize) > maxBytes { return false }

            var rem = chunkSize
            while rem > 0 {
                if buf.isEmpty && !readMore() { return false }
                let take = min(rem, buf.count)
                let ok = buf.withUnsafeBytes { $0.baseAddress.map { onChunk(UnsafeRawBufferPointer(start: $0, count: take)) } ?? false }
                if !ok { return false }
                buf.removeSubrange(buf.startIndex..<buf.index(buf.startIndex, offsetBy: take))
                rem -= take; total += Int64(take)
            }
            while buf.count < 2 { if !readMore() { return false } }
            guard buf[buf.startIndex] == 0x0D && buf[buf.index(after: buf.startIndex)] == 0x0A else { return false }
            buf.removeSubrange(buf.startIndex..<buf.index(buf.startIndex, offsetBy: 2))
        }
    }

    static func streamBody(fd: Int32, head: HTTPHead, maxBytes: Int64, onBytes: (UnsafeRawBufferPointer) -> Bool) -> Int64? {
        var total: Int64 = 0
        func emit(_ raw: UnsafeRawBufferPointer) -> Bool {
            guard raw.count > 0 else { return true }
            guard total + Int64(raw.count) <= maxBytes, onBytes(raw) else { return false }
            total += Int64(raw.count); return true
        }
        if head.isChunked { return consumeChunked(fd: fd, leftover: head.leftover, maxBytes: maxBytes, onChunk: emit) ? total : nil }
        if let cl = head.contentLength, cl < 0 || cl > maxBytes { return nil }
        if !head.leftover.isEmpty {
            let take = head.contentLength.map { min(Int64(head.leftover.count), $0) } ?? Int64(head.leftover.count)
            guard take >= 0, head.leftover.withUnsafeBytes({ $0.baseAddress.map { emit(UnsafeRawBufferPointer(start: $0, count: Int(take))) } ?? true }) else { return nil }
        }
        var buf = [UInt8](repeating: 0, count: 65536)
        while head.contentLength == nil || total < (head.contentLength ?? 0) {
            let need = head.contentLength.map { Int(min(Int64(buf.count), $0 - total)) } ?? buf.count
            let n = Darwin.recv(fd, &buf, need, 0)
            if n < 0 { return nil }
            if n == 0 { if head.contentLength != nil { return nil }; break }
            guard buf.withUnsafeBytes({ $0.baseAddress.map { emit(UnsafeRawBufferPointer(start: $0, count: n)) } ?? false }) else { return nil }
        }
        return total
    }

    static func readBody(fd: Int32, head: HTTPHead, maxBytes: Int) -> Data? {
        if !head.isChunked && (head.contentLength ?? 0) == 0 { return head.leftover }
        var out = Data()
        if let cl = head.contentLength, cl > 0, cl <= Int64(maxBytes) { out.reserveCapacity(Int(cl)) }
        let ok = streamBody(fd: fd, head: head, maxBytes: Int64(maxBytes)) { raw in
            if let base = raw.baseAddress { out.append(base.assumingMemoryBound(to: UInt8.self), count: raw.count) }
            return true
        } != nil
        return ok ? out : nil
    }

    static func streamToFile(fd: Int32, head: HTTPHead, destURL: URL, maxBytes: Int64) -> (sha256: String, written: Int64)? {
        let outFD = Darwin.open(destURL.path, O_WRONLY | O_CREAT | O_TRUNC, 0o644)
        guard outFD >= 0 else { return nil }
        defer { Darwin.close(outFD) }
        var hasher = SHA256()
        guard let written = streamBody(fd: fd, head: head, maxBytes: maxBytes, onBytes: { raw in
            guard let base = raw.baseAddress, writeAll(fd: outFD, ptr: base, count: raw.count) else { return false }
            hasher.update(bufferPointer: raw); return true
        }) else { return nil }
        return (hasher.finalize().hexString, written)
    }
}

@MainActor
final class LocalSendService: ObservableObject {
    nonisolated static let wallpullMulticastIP = "239.255.77.88"
    nonisolated static let wallpullDefaultPort = 53417
    nonisolated static let wallpullChannelID = "wallpull-lan-v2"
    nonisolated static let wallpullPorts = [53417, 53418, 53419, 53420, 53421, 53422]
    nonisolated static let maxLanUploadBytes: Int64 = 4 * 1024 * 1024 * 1024
    nonisolated static let maxClipboardPushBytes: Int64 = 100 * 1024 * 1024

    @Published var peers: [LocalSendPeer] = []
    @Published var localIP = "未连接 Wi-Fi"
    @Published var listeningPort = LocalSendService.wallpullDefaultPort
    @Published var pcCatalog: [PCCatalogItem] = []
    @Published var isScanning = false
    @Published var isLoadingCatalog = false
    @Published var pairPin: String
    @Published var trustedPeers: [TrustedLanPeerRecord] = []
    @Published var pairingRequiredPeer: LocalSendPeer?
    @Published var catalogErrorMessage: String?
    @Published var activePullIDs: Set<String> = []

    let transferState = LocalSendTransferState()
    var transferProgress: TransferProgressState? { get { transferState.transferProgress } set { transferState.transferProgress = newValue } }
    var canCancelTransfer: Bool { get { transferState.canCancelTransfer } set { transferState.canCancelTransfer = newValue } }

    let fingerprint: String
    nonisolated let runtime: LocalSendRuntimeState
    private weak var vault: LocalVaultStore?
    private var beaconTask, reconcileTask, enrichmentTask, activePullTask: Task<Void, Never>?
    private var enrichmentQueue: [EnrichmentJob] = []
    private var selectedPeerFingerprint, lastBoundWiFiIP: String?
    private var transferCancelled = false, isStartingHTTP = false, isStartingUDP = false, isSendingItems = false
    private var probingEndpoints: Set<String> = []
    private var lastKnownEndpoints: [String] = []
    private var peerHeartbeatMeta: [String: (lastSeen: Date, missed: Int)] = [:]
    private let transferCoordinator = StreamingDownloadCoordinator()
    private nonisolated let httpWorkerLimit = DispatchSemaphore(value: 8)

    private struct EnrichmentJob {
        let pcItem: PCCatalogItem; let localItemID: String; let peer: LocalSendPeer; let prefetchStudio: Bool
    }

    nonisolated let lanURLSession: URLSession
    nonisolated let uploadURLSession: URLSession

    var primaryPCPeer: LocalSendPeer? {
        if let sel = selectedPeerFingerprint, let found = peers.first(where: { $0.fingerprint == sel }) { return found }
        return peers.first(where: \.isWallPullPC) ?? peers.first
    }

    init(vault: LocalVaultStore) {
        self.vault = vault
        let ud = UserDefaults.standard
        func persisted(_ key: String, valid: (String) -> Bool, make: () -> String) -> String {
            if let v = ud.string(forKey: key)?.nilIfBlank, valid(v) { return v }
            let gen = make(); ud.set(gen, forKey: key); return gen
        }
        let fp = persisted("wp_device_fingerprint", valid: { !$0.isEmpty }) { UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased() }
        let pin = persisted("wp_lan_pair_pin", valid: { $0.count == 4 && $0.allSatisfy(\.isNumber) }) { String(format: "%04d", Int.random(in: 0...9999)) }
        let loadedTrusted = ud.data(forKey: "wp_lan_trusted_peers").flatMap { try? JSONDecoder().decode([TrustedLanPeerRecord].self, from: $0) } ?? []
        self.fingerprint = fp; self.pairPin = pin; self.trustedPeers = loadedTrusted
        self.lanURLSession = makeLanURLSession(reqTimeout: 15, resTimeout: 180, delegate: LocalSendInsecureLanDelegate())
        self.uploadURLSession = makeLanURLSession(reqTimeout: 60, resTimeout: 600, delegate: LocalSendInsecureLanDelegate())
        self.runtime = LocalSendRuntimeState(fingerprint: fp, alias: vault.deviceAlias.nilIfBlank ?? UIDevice.current.name, pairPin: pin, trustedPeers: loadedTrusted)
        self.lastKnownEndpoints = ud.stringArray(forKey: "wp_last_peer_endpoints") ?? []
        let rt = self.runtime
        vault.onAliasChanged = { rt.updateAlias($0) }
    }

    deinit {
        beaconTask?.cancel(); reconcileTask?.cancel(); enrichmentTask?.cancel(); activePullTask?.cancel()
        transferCoordinator.invalidate(); lanURLSession.invalidateAndCancel(); uploadURLSession.invalidateAndCancel()
        runtime.stopSockets()
    }

    // MARK: - Unified LANClient Helpers
    nonisolated private static func queryEnc(_ raw: String) -> String { raw.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? raw }

    nonisolated static func peerURL(peer: LocalSendPeer, path: String, query: [(String, String)] = [], authToken: String? = nil) -> URL? {
        var qs = query.map { "\($0.0)=\(queryEnc($0.1))" }
        if let tok = authToken, !tok.isEmpty { qs.append("authToken=\(queryEnc(tok))") }
        return URL(string: "\(peer.scheme)://\(peer.ip):\(peer.port)\(path)\(qs.isEmpty ? "" : "?\(qs.joined(separator: "&"))")")
    }

    nonisolated static func makeRequest(
        peer: LocalSendPeer, path: String, query: [(String, String)] = [], method: String = "GET",
        timeout: TimeInterval = 15, cachePolicy: URLRequest.CachePolicy = .reloadIgnoringLocalCacheData,
        body: Data? = nil, contentType: String? = nil, token: String? = nil
    ) -> URLRequest? {
        guard let url = peerURL(peer: peer, path: path, query: query) else { return nil }
        var req = URLRequest(url: url, timeoutInterval: timeout)
        req.httpMethod = method; req.cachePolicy = cachePolicy; req.httpBody = body
        if let contentType { req.setValue(contentType, forHTTPHeaderField: "Content-Type") }
        if let token, !token.isEmpty { req.setValue(token, forHTTPHeaderField: "X-WallPull-Token") }
        return req
    }

    private func authedData(
        peer: LocalSendPeer, path: String, query: [(String, String)] = [], method: String = "GET",
        timeout: TimeInterval = 15, body: Data? = nil, contentType: String? = nil
    ) async -> (data: Data, status: Int)? {
        guard let req = Self.makeRequest(peer: peer, path: path, query: query, method: method, timeout: timeout, body: body, contentType: contentType, token: authToken(for: peer)),
              let (data, resp) = try? await lanURLSession.data(for: req),
              let http = resp as? HTTPURLResponse else { return nil }
        if http.statusCode == 401 { handleUnauthorizedPeer(peer); return (data, 401) }
        if (200...299).contains(http.statusCode) { touchPeerAlive(fingerprint: peer.fingerprint) }
        return (data, http.statusCode)
    }

    nonisolated private static func decodeDeviceInfo(_ obj: Any?) -> LocalSendDeviceInfo? {
        guard let obj, let bytes = try? JSONSerialization.data(withJSONObject: obj) else { return nil }
        return try? JSONDecoder().decode(LocalSendDeviceInfo.self, from: bytes)
    }

    func cancelActiveTransfer() {
        transferCancelled = true; transferCoordinator.cancelAll(); activePullTask?.cancel()
        vault?.showToast("正在安全停止当前传输…")
    }

    // MARK: - Trust & Pairing
    private func persistTrustedPeers(_ list: [TrustedLanPeerRecord]) {
        trustedPeers = list
        if let encoded = try? JSONEncoder().encode(list) { UserDefaults.standard.set(encoded, forKey: "wp_lan_trusted_peers") }
    }
    func rotatePairPin() {
        let nextPin = String(format: "%04d", Int.random(in: 0...9999))
        pairPin = nextPin; UserDefaults.standard.set(nextPin, forKey: "wp_lan_pair_pin")
        runtime.updatePairPin(nextPin); vault?.showToast("已刷新配对码：\(nextPin)")
    }
    func clearTrustedPeers() { runtime.clearTrustedPeers(); persistTrustedPeers([]); pcCatalog = []; vault?.showToast("已解除所有设备配对") }
    private func handleUnauthorizedPeer(_ peer: LocalSendPeer) { persistTrustedPeers(runtime.clearOutgoingToken(for: peer.fingerprint)); pairingRequiredPeer = peer }
    func isPeerTrusted(_ peer: LocalSendPeer) -> Bool { runtime.outgoingToken(for: peer.fingerprint) != nil }
    nonisolated func authToken(for peer: LocalSendPeer) -> String? { runtime.outgoingToken(for: peer.fingerprint) }
    nonisolated func applyAuthHeader(_ req: inout URLRequest, for peer: LocalSendPeer) {
        if let tok = runtime.outgoingToken(for: peer.fingerprint) { req.setValue(tok, forHTTPHeaderField: "X-WallPull-Token") }
    }

    func pair(with peer: LocalSendPeer, pin: String) async -> (ok: Bool, message: String) {
        let cleanPin = pin.trimmed
        guard cleanPin.count == 4, cleanPin.allSatisfy(\.isNumber) else { return (false, "请输入 4 位数字配对码") }
        let clientToken = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
        guard let infoObj = runtime.deviceInfoJSON(),
              let body = try? JSONSerialization.data(withJSONObject: ["info": infoObj, "pin": cleanPin, "clientToken": clientToken]),
              let req = Self.makeRequest(peer: peer, path: "/api/localsend/v2/wallpull/pair", method: "POST", timeout: 8, body: body, contentType: "application/json")
        else { return (false, "构造配对请求失败") }

        do {
            let (data, resp) = try await lanURLSession.data(for: req)
            guard let http = resp as? HTTPURLResponse else { return (false, "对方设备响应无效") }
            let obj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
            if http.statusCode == 200, let serverToken = (obj["token"] as? String)?.nilIfBlank {
                let remoteFP = (obj["fingerprint"] as? String)?.nilIfBlank ?? peer.fingerprint
                let remoteAlias = (obj["alias"] as? String)?.nilIfBlank ?? peer.alias
                persistTrustedPeers(runtime.upsertTrustedPeer(TrustedLanPeerRecord(fingerprint: remoteFP, alias: remoteAlias, incomingToken: clientToken, outgoingToken: serverToken), alternateFingerprint: peer.fingerprint))
                pairingRequiredPeer = nil
                upsertPeer(peer, authVerified: true); touchPeerAlive(fingerprint: peer.fingerprint)
                vault?.showToast("已与「\(remoteAlias)」完成配对")
                return (true, "已与「\(remoteAlias)」完成配对")
            }
            return (false, (obj["message"] as? String)?.nilIfBlank ?? (http.statusCode == 429 ? "配对尝试过于频繁，请稍后再试" : "配对码错误"))
        } catch { return (false, "无法连接到「\(peer.alias)」：\(error.localizedDescription)") }
    }

    func selectPeer(_ peer: LocalSendPeer) { selectedPeerFingerprint = peer.fingerprint; objectWillChange.send() }

    // MARK: - Lifecycle & Discovery
    func start() {
        refreshLocalIP()
        if !runtime.isHTTPBound && !isStartingHTTP { startHTTPServer() }
        if !runtime.isUDPBound && !isStartingUDP { startUDPMulticast() }
        beaconTask?.cancel()
        beaconTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 250_000_000)
            guard !Task.isCancelled else { return }
            await self?.heartbeatPeersAndEndpoints()
            await self?.scanNetwork()
            while !Task.isCancelled {
                if let svc = self {
                    svc.sendMulticastAnnouncement(announce: true)
                    await svc.heartbeatPeersAndEndpoints()
                } else {
                    return
                }
                try? await Task.sleep(nanoseconds: 6_000_000_000)
            }
        }
    }

    func handleAppDidBecomeActive() {
        let currentIP = Self.detectPhysicalWiFiIPv4()
        localIP = currentIP ?? "未连接 Wi-Fi"
        if !runtime.isHTTPBound && !isStartingHTTP { startHTTPServer() }
        if currentIP != lastBoundWiFiIP || !runtime.isUDPBound {
            runtime.closeUDP()
            if !isStartingUDP { startUDPMulticast() }
        }
        sendMulticastAnnouncement(announce: true)
        Task { [weak self] in
            guard let self else { return }
            await self.heartbeatPeersAndEndpoints()
            if self.peers.isEmpty { await self.scanNetwork() }
        }
    }

    func refreshLocalIP() { localIP = Self.detectPhysicalWiFiIPv4() ?? "未连接 Wi-Fi" }

    nonisolated private static func probeRegister(
        scheme: String, ip: String, port: Int, timeout: TimeInterval, infoData: Data, myFP: String, session: URLSession
    ) async -> LocalSendPeer? {
        guard let url = URL(string: "\(scheme)://\(ip):\(port)/api/localsend/v2/register") else { return nil }
        var req = URLRequest(url: url, timeoutInterval: timeout)
        req.httpMethod = "POST"; req.setValue("application/json", forHTTPHeaderField: "Content-Type"); req.httpBody = infoData
        guard let (data, resp) = try? await session.data(for: req),
              (resp as? HTTPURLResponse)?.statusCode == 200,
              let info = try? JSONDecoder().decode(LocalSendDeviceInfo.self, from: data),
              info.fingerprint != myFP, info.isWallPullDevice else { return nil }
        return LocalSendPeer(info: info, ip: ip, fallbackPort: port, schemeOverride: scheme)
    }

    /// 32-way concurrency-capped `/24` scan probing primary port `53417` first.
    func scanNetwork() async {
        guard !isScanning else { return }
        refreshLocalIP(); sendMulticastAnnouncement(announce: true)
        guard let myIP = Self.detectPhysicalWiFiIPv4() else { return }
        let parts = myIP.split(separator: ".")
        guard parts.count == 4 else { return }
        let prefix = "\(parts[0]).\(parts[1]).\(parts[2])"
        isScanning = true; defer { isScanning = false }

        let infoData = runtime.deviceInfoData() ?? Data(), myFP = fingerprint, session = lanURLSession
        let hosts = (1...254).map { "\(prefix).\($0)" }.filter { $0 != myIP }

        func probePorts(_ ports: [Int]) async -> Bool {
            var foundAny = false
            await withTaskGroup(of: LocalSendPeer?.self) { group in
                var idx = 0
                func enqueueNext() {
                    guard idx < hosts.count else { return }
                    let ip = hosts[idx]; idx += 1
                    group.addTask {
                        for port in ports {
                            if let p = await Self.probeRegister(scheme: "http", ip: ip, port: port, timeout: 0.45, infoData: infoData, myFP: myFP, session: session) { return p }
                        }
                        return nil
                    }
                }
                while idx < hosts.count && idx < 32 { enqueueNext() }
                while let result = await group.next() { if let p = result { foundAny = true; upsertPeer(p) }; enqueueNext() }
            }
            return foundAny
        }

        if !(await probePorts([Self.wallpullDefaultPort])) && peers.isEmpty { _ = await probePorts(Array(Self.wallpullPorts.dropFirst())) }
    }

    struct WallPullQRPayload: Sendable, Equatable {
        let host: String
        let port: Int?
        let pin: String?
    }

    enum QRPairOutcome {
        case paired(LocalSendPeer)
        case connectedNeedsPin(LocalSendPeer)
        case pinRejected(LocalSendPeer, String)
        case invalidQR
        case unreachable(String)
    }

    nonisolated static func parseWallPullQRPayload(_ raw: String) -> WallPullQRPayload? {
        let trimmed = raw.trimmed
        guard !trimmed.isEmpty, trimmed.count <= 256, !trimmed.contains(" ") else { return nil }
        let candidate = trimmed.contains("://") ? trimmed : "http://\(trimmed)"
        guard let comps = URLComponents(string: candidate) else { return nil }
        let scheme = (comps.scheme ?? "http").lowercased()
        guard scheme == "http" || scheme == "https" || scheme == "wallpull" else { return nil }

        let queryItems = comps.queryItems ?? []
        let queryHost = queryItems.first(where: { $0.name.lowercased() == "host" || $0.name.lowercased() == "ip" })?.value
        let rawHost: String
        if scheme == "wallpull", let qh = queryHost, !qh.isEmpty { rawHost = qh }
        else if let h = comps.host, !h.isEmpty { rawHost = h }
        else { return nil }

        let allowedHost = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: ".-:"))
        guard rawHost.unicodeScalars.allSatisfy({ allowedHost.contains($0) }),
              !rawHost.hasPrefix("."), !rawHost.hasSuffix(".") else { return nil }

        let resolvedPort = comps.port ?? queryItems.first(where: { $0.name.lowercased() == "port" })?.value.flatMap(Int.init)
        if let p = resolvedPort, !(1...65535).contains(p) { return nil }

        let rawPin = queryItems.first(where: { $0.name.lowercased() == "pin" })?.value?.trimmed
        let validPin = rawPin.flatMap { ($0.count == 4 && $0.allSatisfy(\.isNumber)) ? $0 : nil }
        return WallPullQRPayload(host: rawHost, port: resolvedPort, pin: validPin)
    }

    private func probeAndConnectPeer(ip: String, ports: [Int]) async -> LocalSendPeer? {
        let infoData = runtime.deviceInfoData() ?? Data()
        for port in ports {
            for scheme in ["http", "https"] {
                if let peer = await Self.probeRegister(scheme: scheme, ip: ip, port: port, timeout: 2, infoData: infoData, myFP: fingerprint, session: lanURLSession) {
                    upsertPeer(peer, authVerified: false)
                    selectPeer(peer)
                    return peer
                }
            }
        }
        return nil
    }

    func connectManualIP(_ rawInput: String) async -> Bool {
        let trimmed = rawInput.trimmed
        guard !trimmed.isEmpty else { return false }
        let hostPort = trimmed.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false)
        guard let ipPart = hostPort.first, !ipPart.isEmpty else { return false }
        let ip = String(ipPart), ports = (hostPort.count > 1 ? Int(hostPort[1]) : nil).map { [$0] } ?? Self.wallpullPorts
        if let peer = await probeAndConnectPeer(ip: ip, ports: ports) {
            vault?.showToast("已连接：\(peer.alias)"); return true
        }
        vault?.showToast("未能在 \(trimmed) 检测到 WallPull 服务（请确认端口为 53417）", isError: true)
        return false
    }

    func connectAndPairFromQR(_ rawPayload: String, onConnecting: @MainActor (String) -> Void, onVerifyingPin: @MainActor () -> Void, needsPinToast: @MainActor (String) -> String) async -> QRPairOutcome {
        guard let parsed = Self.parseWallPullQRPayload(rawPayload) else { return .invalidQR }
        let ports = parsed.port.map { [$0] } ?? Self.wallpullPorts
        onConnecting(parsed.host)
        guard let peer = await probeAndConnectPeer(ip: parsed.host, ports: ports) else {
            return .unreachable(parsed.host)
        }
        guard let pin = parsed.pin else {
            vault?.showToast(needsPinToast(peer.alias))
            return .connectedNeedsPin(peer)
        }
        onVerifyingPin()
        let (ok, message) = await pair(with: peer, pin: pin)
        return ok ? .paired(peer) : .pinRejected(peer, message)
    }

    private func authedDecode<T: Decodable>(_ type: T.Type, peer: LocalSendPeer, path: String, query: [(String, String)] = [], timeout: TimeInterval = 15) async -> (value: T?, status: Int)? {
        guard let res = await authedData(peer: peer, path: path, query: query, timeout: timeout) else { return nil }
        return (res.status == 200 ? (try? JSONDecoder().decode(type, from: res.data)) : nil, res.status)
    }

    // MARK: - PC Catalog, Media URLs & Studio APIs
    func fetchPCCatalog(from peer: LocalSendPeer) async {
        guard !isLoadingCatalog else { return }
        isLoadingCatalog = true; catalogErrorMessage = nil; defer { isLoadingCatalog = false }
        guard let res = await authedDecode([PCCatalogItem].self, peer: peer, path: "/api/localsend/v2/wallpull/catalog", timeout: 8) else {
            catalogErrorMessage = "无法连接到「\(peer.alias)」，请检查网络后重试"; return
        }
        if res.status == 401 { catalogErrorMessage = nil; return }
        guard let items = res.value else { catalogErrorMessage = "获取「\(peer.alias)」壁纸目录失败，请重试"; return }
        pairingRequiredPeer = nil; catalogErrorMessage = nil; pcCatalog = items
        reconcileTask?.cancel()
        reconcileTask = Task { [weak self] in await self?.reconcileVaultWithCatalog(items, peer: peer) }
    }

    func pcThumbURL(for item: PCCatalogItem, peer: LocalSendPeer) -> URL? { Self.peerURL(peer: peer, path: "/api/localsend/v2/wallpull/thumb", query: [("id", item.id)], authToken: authToken(for: peer)) }
    func pcAssetURL(for item: PCCatalogItem, peer: LocalSendPeer, variantIndex: Int = 0) -> URL? { Self.peerURL(peer: peer, path: "/api/localsend/v2/wallpull/asset", query: [("id", item.id), ("index", "\(variantIndex)")], authToken: authToken(for: peer)) }
    func pcPreviewVideoURL(for item: PCCatalogItem, peer: LocalSendPeer) -> URL? { Self.peerURL(peer: peer, path: "/api/localsend/v2/wallpull/preview-video", query: [("id", item.id)], authToken: authToken(for: peer)) }
    func cachedThumbImage(for item: PCCatalogItem, peer: LocalSendPeer) -> UIImage? { PCThumbnailCache.shared.image(forKey: "\(peer.ip):\(item.id)") }
    func makePCThumbRequest(for item: PCCatalogItem, peer: LocalSendPeer) -> URLRequest? {
        guard let url = pcThumbURL(for: item, peer: peer) else { return nil }
        var req = URLRequest(url: url, timeoutInterval: 10); req.cachePolicy = .returnCacheDataElseLoad
        applyAuthHeader(&req, for: peer); return req
    }

    func fetchStudioManifest(remoteID: String, peer: LocalSendPeer) async -> StudioManifestDTO? {
        await authedDecode(StudioManifestDTO.self, peer: peer, path: "/api/localsend/v2/wallpull/studio/manifest", query: [("id", remoteID)], timeout: 15)?.value
    }

    func renderStudioFrame(remoteID: String, visibleLayers: [Int], maxDimension: Int = 2048, preserveTransparency: Bool = true, trimBounds: Bool = false, peer: LocalSendPeer) async -> UIImage? {
        let bodyObj: [String: Any] = ["id": remoteID, "visibleLayers": visibleLayers, "maxDimension": maxDimension, "preserveTransparency": preserveTransparency, "trimBounds": trimBounds]
        guard let body = try? JSONSerialization.data(withJSONObject: bodyObj),
              let res = await authedData(peer: peer, path: "/api/localsend/v2/wallpull/studio/render", method: "POST", timeout: 30, body: body, contentType: "application/json"),
              res.status == 200 else { return nil }
        let rawData = res.data
        return await Task.detached(priority: .userInitiated) { UIImage(data: rawData).map { $0.preparingForDisplay() ?? $0 } }.value
    }

    func fetchAndCacheOfflineBundle(remoteID: String, localItemID: String, peer: LocalSendPeer) async -> OfflineStudioBundle? {
        guard let vault, let res = await authedData(peer: peer, path: "/api/localsend/v2/wallpull/studio/offline-bundle", query: [("id", remoteID)], timeout: 45),
              res.status == 200 else { return nil }
        let rawData = res.data
        let decoded = await Task.detached(priority: .userInitiated) { () -> (OfflineStudioBundle, [String: Data])? in
            guard let dto = try? JSONDecoder().decode(OfflineBundleResponseDTO.self, from: rawData) else { return nil }
            var layers: [OfflineStudioGroupLayer] = [], pngMap: [String: Data] = [:]
            for (idx, g) in dto.groups.enumerated() {
                guard let png = Data(base64Encoded: g.pngBase64) else { continue }
                let fn = "grp_\(idx).png"; pngMap[fn] = png
                layers.append(OfflineStudioGroupLayer(key: g.key, title: g.title, role: g.role, defaultVisible: g.defaultVisible, pngFileName: fn))
            }
            return layers.isEmpty ? nil : (OfflineStudioBundle(canvasWidth: dto.manifest.canvasWidth, canvasHeight: dto.manifest.canvasHeight, groups: layers), pngMap)
        }.value
        guard let (bundle, pngMap) = decoded else { return nil }
        await vault.saveOfflineStudioBundleAsync(bundle, groupImages: pngMap, for: localItemID)
        return bundle
    }

    // MARK: - Unified Catalog Reconciliation & Secondary Asset Enrichment
    private func enrichSecondaryAssets(pcItem: PCCatalogItem, localItemID: String, peer: LocalSendPeer, generateLocalPreviewFallback: Bool, prefetchStudio: Bool) async {
        guard let vault, let existing = vault.items.first(where: { $0.id == localItemID }) else { return }
        let session = lanURLSession, token = authToken(for: peer)

        if pcItem.isVideo && existing.previewVideoFileName == nil {
            var prev = await Self.downloadPreviewVideo(for: pcItem, localItemID: localItemID, peer: peer, previewsDir: vault.previewsDir, session: session, token: token)
            if prev == nil && generateLocalPreviewFallback, let live = vault.items.first(where: { $0.id == localItemID }) {
                prev = await LocalVaultStore.generateLightweightVideoPreview(srcURL: vault.mediaURL(for: live), id: localItemID, previewsDir: vault.previewsDir)
            }
            if let prev { vault.updateItemMetadata(id: localItemID) { $0.previewVideoFileName = prev } }
        }
        if !pcItem.isVideo, (pcItem.assetCount ?? 1) > 1, (existing.additionalFiles ?? []).isEmpty {
            let extras = await Self.downloadAdditionalVariants(for: pcItem, localItemID: localItemID, peer: peer, mediaDir: vault.mediaDir, session: session, token: token)
            if !extras.isEmpty { vault.updateItemMetadata(id: localItemID) { $0.additionalFiles = extras } }
        }
        if pcItem.hasMusic, (existing.audioTracks ?? []).isEmpty {
            let tracks = await Self.downloadAudioTracks(for: pcItem, localItemID: localItemID, peer: peer, audioDir: vault.audioDir, session: session, token: token)
            if !tracks.isEmpty { vault.updateItemMetadata(id: localItemID) { $0.audioTracks = tracks } }
        }
        if prefetchStudio && pcItem.supportsStudio {
            _ = await fetchAndCacheOfflineBundle(remoteID: pcItem.id, localItemID: localItemID, peer: peer)
        }
    }

    private func reconcileVaultWithCatalog(_ catalog: [PCCatalogItem], peer: LocalSendPeer) async {
        guard let vault else { return }
        let byRemote = Dictionary(catalog.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let byTitle = Dictionary(catalog.map { ($0.title, $0) }, uniquingKeysWith: { a, _ in a })

        var matchedPairs: [(localID: String, pc: PCCatalogItem)] = []
        var metaPatches: [String: (rid: String?, rating: String?, layers: Bool)] = [:]
        for ex in vault.items {
            let matchedPC: PCCatalogItem? = (ex.remoteID?.isEmpty == false)
                ? byRemote[ex.remoteID ?? ""]
                : byTitle[ex.title].flatMap { ($0.mediaType == ex.mediaType.rawValue && $0.fileSize == ex.fileSize) ? $0 : nil }
            guard let pc = matchedPC else { continue }
            matchedPairs.append((ex.id, pc))
            let needRID = ex.remoteID == nil, needRating = ex.contentRating == nil && !(pc.contentRating?.isEmpty ?? true), needLayers = pc.supportsStudio && ex.hasSceneLayers != true
            if needRID || needRating || needLayers { metaPatches[ex.id] = (needRID ? pc.id : nil, needRating ? pc.contentRating : nil, needLayers) }
        }
        if !metaPatches.isEmpty {
            let patches = metaPatches
            vault.patchItems { item in
                guard let p = patches[item.id] else { return false }
                if let rid = p.rid { item.remoteID = rid }
                if let r = p.rating { item.contentRating = r }
                if p.layers { item.hasSceneLayers = true }
                return true
            }
        }
        for pair in matchedPairs {
            if Task.isCancelled { return }
            while !activePullIDs.isEmpty && !Task.isCancelled { try? await Task.sleep(nanoseconds: 250_000_000) }
            if Task.isCancelled || enrichmentQueue.contains(where: { $0.localItemID == pair.localID }) { continue }
            await enrichSecondaryAssets(pcItem: pair.pc, localItemID: pair.localID, peer: peer, generateLocalPreviewFallback: false, prefetchStudio: false)
        }
        vault.saveCatalog()
    }

    nonisolated private static func authedDownloadToFile(peer: LocalSendPeer, path: String, query: [(String, String)], timeout: TimeInterval, destURL: URL, session: URLSession, token: String?) async -> (ok: Bool, suggestedFilename: String?) {
        guard let req = makeRequest(peer: peer, path: path, query: query, timeout: timeout, token: token),
              let (tmpURL, resp) = try? await session.download(for: req) else { return (false, nil) }
        defer { try? FileManager.default.removeItem(at: tmpURL) }
        guard let http = resp as? HTTPURLResponse, http.statusCode == 200 || http.statusCode == 206 else { return (false, nil) }
        return (FileManager.default.replaceItem(at: destURL, movingFrom: tmpURL), resp.suggestedFilename)
    }

    nonisolated private static func downloadPreviewVideo(for pcItem: PCCatalogItem, localItemID: String, peer: LocalSendPeer, previewsDir: URL, session: URLSession, token: String?) async -> String? {
        guard pcItem.isVideo else { return nil }
        let localName = "\(localItemID)_prev_hd.mp4", dst = previewsDir.appendingPathComponent(localName)
        guard (await authedDownloadToFile(peer: peer, path: "/api/localsend/v2/wallpull/preview-video", query: [("id", pcItem.id)], timeout: 45, destURL: dst, session: session, token: token)).ok else { return nil }
        if let track = AVURLAsset(url: dst).tracks(withMediaType: .video).first {
            let sz = track.naturalSize.applying(track.preferredTransform), pw = abs(sz.width), ph = abs(sz.height)
            var aspectOk = pw > 1 && ph > 1
            if aspectOk, let raw = pcItem.resolution {
                let nums = raw.components(separatedBy: CharacterSet.decimalDigits.inverted).compactMap(Double.init)
                if nums.count >= 2 && nums[0] > 0 && nums[1] > 0 { aspectOk = abs((pw / max(1, ph)) - (CGFloat(nums[0]) / max(1, CGFloat(nums[1])))) <= 0.16 }
            }
            if max(pw, ph) >= 900 && aspectOk { return localName }
        }
        try? FileManager.default.removeItem(at: dst); return nil
    }

    nonisolated private static func downloadAdditionalVariants(for pcItem: PCCatalogItem, localItemID: String, peer: LocalSendPeer, mediaDir: URL, session: URLSession, token: String?) async -> [String] {
        let count = pcItem.assetCount ?? 1
        guard count > 1 else { return [] }
        let safeExt = pcItem.fileName.lowerPathExt.nilIfBlank ?? "png"
        var out: [String] = []
        for idx in 1..<count {
            let tmpDst = mediaDir.appendingPathComponent("\(localItemID)_v\(idx).tmp")
            let res = await authedDownloadToFile(peer: peer, path: "/api/localsend/v2/wallpull/asset", query: [("id", pcItem.id), ("index", "\(idx)")], timeout: 90, destURL: tmpDst, session: session, token: token)
            guard res.ok else { continue }
            let localName = "\(localItemID)_v\(idx).\(res.suggestedFilename?.lowerPathExt.nilIfBlank ?? safeExt)"
            if FileManager.default.replaceItem(at: mediaDir.appendingPathComponent(localName), movingFrom: tmpDst) { out.append(localName) }
            else { try? FileManager.default.removeItem(at: tmpDst) }
        }
        return out
    }

    nonisolated private static func downloadAudioTracks(for pcItem: PCCatalogItem, localItemID: String, peer: LocalSendPeer, audioDir: URL, session: URLSession, token: String?) async -> [VaultAudioTrack] {
        guard let dtos = pcItem.audioTracks, !dtos.isEmpty else { return [] }
        var out: [VaultAudioTrack] = []
        for dto in dtos where !(dto.isEmbedded == true && pcItem.isVideo) {
            let localName = "\(localItemID)_\(dto.index).\(dto.fileName.lowerPathExt.nilIfBlank ?? "mp3")"
            let res = await authedDownloadToFile(peer: peer, path: "/api/localsend/v2/wallpull/audio", query: [("id", pcItem.id), ("track", "\(dto.index)")], timeout: 45, destURL: audioDir.appendingPathComponent(localName), session: session, token: token)
            if res.ok { out.append(VaultAudioTrack(id: "\(localItemID)_\(dto.index)", title: dto.name, fileName: localName, durationSeconds: nil)) }
        }
        return out
    }

    // MARK: - Pull Catalog Items to iPad Vault
    private enum MainAssetDownloadOutcome { case success(VaultItem), pairingRequired, failed, cancelled }

    nonisolated private static func downloadMainAssetAndBuildVaultItem(
        item: PCCatalogItem, peer: LocalSendPeer, token: String?, coordinator: StreamingDownloadCoordinator,
        mediaDir: URL, thumbsDir: URL, onBytes: @escaping @Sendable (Int64, Int64) -> Void
    ) async -> MainAssetDownloadOutcome {
        guard let req = makeRequest(peer: peer, path: "/api/localsend/v2/wallpull/asset", query: [("id", item.id)], timeout: 210, token: token) else { return .failed }
        let localTempURL: URL, httpResp: HTTPURLResponse
        do { (localTempURL, httpResp) = try await coordinator.download(request: req, onBytes: onBytes) }
        catch {
            let ns = error as NSError
            return (error is CancellationError || (ns.domain == NSURLErrorDomain && ns.code == NSURLErrorCancelled)) ? .cancelled : .failed
        }
        defer { try? FileManager.default.removeItem(at: localTempURL) }
        if httpResp.statusCode == 401 { return .pairingRequired }
        guard httpResp.statusCode == 200 || httpResp.statusCode == 206 else { return .failed }
        if Task.isCancelled { return .cancelled }

        let newID = UUID().uuidString, ext = item.fileName.lowerPathExt
        let ct = (httpResp.value(forHTTPHeaderField: "Content-Type") ?? "").lowercased()
        let safeExt = (item.isVideo && ct.contains("video/mp4")) ? "mp4" : (ext.isEmpty ? (item.isVideo ? "mp4" : "png") : ext)
        let storedFileName = "\(newID).\(safeExt)"
        guard let analyzed = LocalVaultStore.analyzeAndWriteMedia(from: localTempURL, id: newID, storedFileName: storedFileName, safeExt: safeExt, mediaDir: mediaDir, thumbsDir: thumbsDir, isCutoutHint: false) else { return .failed }
        return .success(.fromAnalyzed(
            id: newID, title: item.title, fileName: storedFileName, analyzed: analyzed, sourceDevice: peer.alias,
            contentRating: item.contentRating, isFavorite: item.isPCFavorite, remoteID: item.id, hasSceneLayers: item.supportsStudio
        ))
    }

    private func enqueueBackgroundEnrichment(_ job: EnrichmentJob) {
        enrichmentQueue.append(job)
        if activePullIDs.isEmpty { startEnrichmentWorkerIfNeeded() }
    }

    private func startEnrichmentWorkerIfNeeded() {
        guard enrichmentTask == nil, !enrichmentQueue.isEmpty else { return }
        enrichmentTask = Task { [weak self] in
            guard let self else { return }
            defer { self.enrichmentTask = nil }
            while !self.enrichmentQueue.isEmpty && !Task.isCancelled {
                while !self.activePullIDs.isEmpty && !Task.isCancelled { try? await Task.sleep(nanoseconds: 250_000_000) }
                guard !Task.isCancelled, !self.enrichmentQueue.isEmpty else { break }
                let job = self.enrichmentQueue.removeFirst()
                await self.enrichSecondaryAssets(pcItem: job.pcItem, localItemID: job.localItemID, peer: job.peer, generateLocalPreviewFallback: true, prefetchStudio: job.prefetchStudio)
            }
            self.vault?.saveCatalog()
        }
    }

    func pullCatalogItemsToVault(_ selected: [PCCatalogItem], from peer: LocalSendPeer) async {
        guard !selected.isEmpty, let vault else { return }
        if !activePullIDs.isEmpty { vault.showToast("已有传输任务进行中，请等待或先停止"); return }
        guard isPeerTrusted(peer) else { pairingRequiredPeer = peer; return }
        let pendingRaw = selected.filter { !vault.hasImportedCatalogItem($0) }
        if pendingRaw.isEmpty { vault.showToast("所选壁纸已全部在离线库中，无需重复下载"); return }

        let stages: [([PCCatalogItem], Int)] = [
            (pendingRaw.filter { !$0.isVideo }.sorted { $0.fileSize < $1.fileSize }, 3),
            (pendingRaw.filter { $0.isVideo && $0.fileSize < 40_000_000 }.sorted { $0.fileSize < $1.fileSize }, 2),
            (pendingRaw.filter { $0.isVideo && $0.fileSize >= 40_000_000 }.sorted { $0.fileSize < $1.fileSize }, 1),
        ]
        let total = pendingRaw.count, totalEstBytes = max(Int64(1), pendingRaw.reduce(0) { $0 + max(Int64(1), $1.fileSize) })
        activePullIDs = Set(pendingRaw.map(\.id)); transferCancelled = false; canCancelTransfer = true
        transferProgress = TransferProgressState(title: "准备接收 \(total) 项壁纸…", currentFileIndex: 0, totalFiles: total, fraction: 0.02, bytesTransferred: 0, totalBytes: totalEstBytes)

        let runner = Task<Void, Never> { @MainActor [weak self] in
            guard let self, let vault = self.vault else { return }
            @MainActor final class PullRunState {
                var completedBytes: Int64 = 0, importedCount = 0, processedCount = 0, failedCount = 0, hitPairing = false
                var inFlight: [String: (item: PCCatalogItem, written: Int64, startedAt: Date)] = [:]
                var pendingBatch: [(pc: PCCatalogItem, item: VaultItem)] = []
                var lastBatchFlush = Date(), lastBytesSample: Int64 = 0, lastSampleTime = Date(), lastPublish = Date.distantPast, smoothedBps = 0.0
            }
            let st = PullRunState()
            let coordinator = self.transferCoordinator, mDir = vault.mediaDir, tDir = vault.thumbsDir
            let authTok = self.authToken(for: peer), shouldPrefetchStudio = total <= 12

            let flushBatch: @MainActor () -> Void = {
                guard !st.pendingBatch.isEmpty else { return }
                let pairs = st.pendingBatch; st.pendingBatch.removeAll(keepingCapacity: true); st.lastBatchFlush = Date()
                let added = vault.insertStreamedItems(pairs.map(\.item))
                if added > 0 {
                    st.importedCount += added; self.touchPeerAlive(fingerprint: peer.fingerprint)
                    for pair in pairs { self.enqueueBackgroundEnrichment(EnrichmentJob(pcItem: pair.pc, localItemID: pair.item.id, peer: peer, prefetchStudio: shouldPrefetchStudio)) }
                }
            }

            let publishProgress: @MainActor (Bool) -> Void = { [weak self] force in
                guard let self else { return }
                let now = Date()
                if !force && now.timeIntervalSince(st.lastPublish) < 0.14 { return }
                let liveBytes = st.completedBytes + st.inFlight.values.reduce(Int64(0)) { $0 + $1.written }
                let dt = now.timeIntervalSince(st.lastSampleTime)
                if dt >= 0.25 {
                    let delta = max(Int64(0), liveBytes - st.lastBytesSample)
                    st.smoothedBps = (delta == 0 && dt >= 0.45) ? (st.smoothedBps < 51_200 ? 0 : st.smoothedBps * 0.45)
                        : (st.smoothedBps > 0 ? st.smoothedBps * 0.65 + (Double(delta) / dt) * 0.35 : Double(delta) / dt)
                    st.lastBytesSample = liveBytes; st.lastSampleTime = now
                }
                st.lastPublish = now
                let active = st.inFlight.values.max(by: { $0.item.fileSize < $1.item.fileSize })
                let (titleText, stageHint): (String, String?) = active.map {
                    ($0.item.isVideo && $0.written == 0 && now.timeIntervalSince($0.startedAt) > 1.2)
                        ? ("转码准备 · \($0.item.title)", "电脑端视频适配中…") : ("下载 · \($0.item.title)", nil)
                } ?? ("正在收入壁纸 (\(st.processedCount)/\(total))", nil)
                self.transferProgress = TransferProgressState(
                    title: titleText, currentFileIndex: min(total, max(1, st.processedCount + (st.inFlight.isEmpty ? 0 : 1))),
                    totalFiles: total, fraction: min(0.99, max(0.02, Double(liveBytes) / Double(max(totalEstBytes, liveBytes)))),
                    bytesTransferred: liveBytes, totalBytes: totalEstBytes, bytesPerSecond: st.smoothedBps, stageHint: stageHint
                )
            }

            let heartbeat = Task<Void, Never> { @MainActor in
                while !Task.isCancelled { try? await Task.sleep(nanoseconds: 500_000_000); if !Task.isCancelled { publishProgress(false) } }
            }
            defer {
                heartbeat.cancel(); flushBatch(); self.activePullIDs.removeAll(); self.canCancelTransfer = false
                self.transferProgress = nil; vault.saveCatalog(); self.startEnrichmentWorkerIfNeeded()
            }

            for (stageItems, maxConc) in stages {
                guard !stageItems.isEmpty, !self.transferCancelled, !st.hitPairing, !Task.isCancelled else { continue }
                var nextIdx = 0
                await withTaskGroup(of: (PCCatalogItem, MainAssetDownloadOutcome).self) { group in
                    @MainActor func spawnNext() {
                        let target = stageItems[nextIdx]; nextIdx += 1; let tid = target.id
                        st.inFlight[tid] = (target, 0, Date()); publishProgress(true)
                        group.addTask {
                            let outcome = await Self.downloadMainAssetAndBuildVaultItem(
                                item: target, peer: peer, token: authTok, coordinator: coordinator, mediaDir: mDir, thumbsDir: tDir,
                                onBytes: { written, _ in Task { @MainActor in guard st.inFlight[tid] != nil else { return }; st.inFlight[tid]?.written = written; publishProgress(false) } }
                            )
                            return (target, outcome)
                        }
                    }
                    while nextIdx < stageItems.count && nextIdx < maxConc { spawnNext() }
                    while let (finishedItem, outcome) = await group.next() {
                        let prevWritten = st.inFlight.removeValue(forKey: finishedItem.id)?.written ?? 0
                        st.processedCount += 1
                        switch outcome {
                        case .success(let built):
                            st.completedBytes += max(prevWritten, built.fileSize); st.pendingBatch.append((finishedItem, built))
                            if st.pendingBatch.count >= 4 || Date().timeIntervalSince(st.lastBatchFlush) >= 0.14 { flushBatch() }
                        case .pairingRequired: st.hitPairing = true; self.transferCancelled = true; coordinator.cancelAll(); group.cancelAll()
                        case .cancelled: st.completedBytes += prevWritten
                        case .failed: st.failedCount += 1
                        }
                        publishProgress(true)
                        if !self.transferCancelled && !st.hitPairing && !Task.isCancelled && nextIdx < stageItems.count { spawnNext() }
                        else if self.transferCancelled || st.hitPairing || Task.isCancelled { group.cancelAll() }
                    }
                }
                flushBatch()
            }

            if st.hitPairing { self.handleUnauthorizedPeer(peer); vault.showToast("连接需验证配对码", isError: true) }
            else if self.transferCancelled || Task.isCancelled { vault.showToast("已停止传输（已完成 \(st.importedCount) 项）") }
            else if st.failedCount > 0 && st.importedCount > 0 { Haptics.notify(.warning); vault.showToast("已收入 \(st.importedCount) 项，\(st.failedCount) 项失败") }
            else if st.importedCount > 0 { Haptics.notify(.success); vault.showToast("已无损收入 \(st.importedCount) 项到离线库") }
            else { vault.showToast("收入失败，请检查网络连接", isError: true) }
        }
        activePullTask = runner; await runner.value; activePullTask = nil
    }

    // MARK: - Outbound Upload to PC / Peer
    func sendVaultItems(_ items: [VaultItem], to peer: LocalSendPeer, targetMode: String = "vault", overrideMediaURLs: [String: URL] = [:]) async {
        guard !items.isEmpty, let vault else { return }
        if isSendingItems || !activePullIDs.isEmpty { vault.showToast("已有传输任务进行中，请等待或先停止"); return }
        isSendingItems = true; transferCancelled = false; canCancelTransfer = false
        transferProgress = TransferProgressState(title: "正在准备发送到「\(peer.alias)」…", currentFileIndex: 0, totalFiles: items.count, fraction: 0.05)
        defer { isSendingItems = false; transferProgress = nil }

        let itemURLs = items.compactMap { item -> (VaultItem, URL)? in
            let u = overrideMediaURLs[item.id] ?? vault.mediaURL(for: item)
            return FileManager.default.fileExists(atPath: u.path) ? (item, u) : nil
        }
        guard !itemURLs.isEmpty else { vault.showToast("没有找到可发送的本地文件", isError: true); return }

        let (fileDTOs, prepared, tempFiles) = await Task.detached(priority: .userInitiated) { () -> ([String: [String: Any]], [(id: String, url: URL)], [URL]) in
            var dtos: [String: [String: Any]] = [:], list: [(String, URL)] = [], temps: [URL] = []
            for (item, origURL) in itemURLs {
                autoreleasepool {
                    var effURL = origURL, ext = origURL.pathExtension.lowercased()
                    if item.mediaType == .image && (ext == "heic" || ext == "heif"),
                       let jpg = UIImage(contentsOfFile: origURL.path)?.jpegData(compressionQuality: 0.94) {
                        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("ls_tx_\(UUID().uuidString).jpg")
                        if (try? jpg.write(to: tmp, options: [.atomic])) != nil { effURL = tmp; ext = "jpg"; temps.append(tmp) }
                    }
                    let sz = FileManager.default.fileSize(at: effURL)
                    guard sz > 0, let digest = LocalVaultStore.streamedFullSHA256(effURL) else { return }
                    let mime = item.mediaType == .video ? "video/\(ext == "mov" ? "quicktime" : "mp4")" : "image/\(ext == "jpg" ? "jpeg" : ext)"
                    var meta: [String: Any] = ["wallpullTarget": targetMode, "wallpullTitle": item.title]
                    if let rid = item.remoteID { meta["wallpullItemId"] = rid }
                    if item.supportsLayerStudio { meta["wallpullHasSceneLayers"] = true }
                    if let cr = item.contentRating { meta["wallpullContentRating"] = cr }
                    dtos[item.id] = ["id": item.id, "fileName": "\(item.title).\(ext.isEmpty ? "png" : ext)", "size": sz, "fileType": mime, "sha256": digest, "metadata": meta]
                    list.append((item.id, effURL))
                }
            }
            return (dtos, list, temps)
        }.value
        defer { tempFiles.forEach { try? FileManager.default.removeItem(at: $0) } }
        guard !prepared.isEmpty else { vault.showToast("无法读取本地壁纸文件", isError: true); return }

        guard let infoObj = runtime.deviceInfoJSON(),
              let prepBody = try? JSONSerialization.data(withJSONObject: ["info": infoObj, "files": fileDTOs]),
              let prepRes = await authedData(peer: peer, path: "/api/localsend/v2/prepare-upload", method: "POST", timeout: 10, body: prepBody, contentType: "application/json")
        else { vault.showToast("发送失败：无法连接「\(peer.alias)」", isError: true); return }

        if prepRes.status == 401 { vault.showToast("发送给「\(peer.alias)」需要配对验证", isError: true); return }
        if prepRes.status == 204 { vault.showToast("「\(peer.alias)」已确认无需重复发送"); return }
        guard prepRes.status == 200, let json = try? JSONSerialization.jsonObject(with: prepRes.data) as? [String: Any],
              let sessionId = json["sessionId"] as? String, let tokenMap = json["files"] as? [String: String] else {
            vault.showToast("发送被「\(peer.alias)」拒绝", isError: true); return
        }

        var activeSid: String? = sessionId
        do {
            for (idx, entry) in prepared.enumerated() {
                guard let tok = tokenMap[entry.id],
                      let upReq = Self.makeRequest(peer: peer, path: "/api/localsend/v2/upload", query: [("sessionId", sessionId), ("fileId", entry.id), ("token", tok)], method: "POST", timeout: 600, contentType: "application/octet-stream", token: authToken(for: peer)) else { continue }
                transferProgress = TransferProgressState(title: "正在发送到「\(peer.alias)」", currentFileIndex: idx + 1, totalFiles: prepared.count, fraction: Double(idx + 1) / Double(prepared.count))
                let (_, upResp) = try await uploadURLSession.upload(for: upReq, fromFile: entry.url)
                if let h = upResp as? HTTPURLResponse, h.statusCode == 401 {
                    await cancelRemoteUploadSession(sessionId, on: peer); handleUnauthorizedPeer(peer)
                    vault.showToast("发送给「\(peer.alias)」需要配对验证", isError: true); return
                }
                if let h = upResp as? HTTPURLResponse, h.statusCode != 200 { throw URLError(.cannotWriteToFile) }
            }
            activeSid = nil; touchPeerAlive(fingerprint: peer.fingerprint); Haptics.notify(.success)
            let doneMsg: String
            if targetMode == "clipboard" { doneMsg = "已隔空推送到「\(peer.alias)」剪贴板" }
            else if targetMode == "desktop" { doneMsg = "已推给「\(peer.alias)」并设为电脑桌面" }
            else { doneMsg = "已无损发送 \(prepared.count) 项给「\(peer.alias)」" }
            vault.showToast(doneMsg)
        } catch {
            if let sid = activeSid { await cancelRemoteUploadSession(sid, on: peer) }
            vault.showToast("发送失败：\(error.localizedDescription)", isError: true)
        }
    }

    func remoteApplyOnPC(itemID: String, assetIndex: Int? = nil, to peer: LocalSendPeer) async {
        guard let vault else { return }
        var bodyObj: [String: Any] = ["id": itemID]
        if let assetIndex { bodyObj["assetIndex"] = assetIndex }
        guard let reqBody = try? JSONSerialization.data(withJSONObject: bodyObj),
              let res = await authedData(peer: peer, path: "/api/localsend/v2/wallpull/remote-apply", method: "POST", timeout: 10, body: reqBody, contentType: "application/json")
        else { vault.showToast("无法连接「\(peer.alias)」切换桌面", isError: true); return }
        if res.status == 401 {
            handleUnauthorizedPeer(peer)
            vault.showToast("切换电脑桌面需要先验证配对码", isError: true)
            return
        }
        guard res.status == 200 else {
            vault.showToast("电脑端切换桌面失败（状态码 \(res.status)）", isError: true)
            return
        }
        touchPeerAlive(fingerprint: peer.fingerprint)
        Haptics.notify(.success)
        vault.showToast("已隔空设为「\(peer.alias)」桌面壁纸")
    }

    func sendPickedFilesToPC(urls: [URL], names: [String], to peer: LocalSendPeer, targetMode: String = "vault") async {
        defer { urls.forEach { try? FileManager.default.removeItem(at: $0) } }
        guard !urls.isEmpty, let vault else { return }
        if isSendingItems || !activePullIDs.isEmpty { vault.showToast("已有传输任务进行中，请等待或先停止"); return }
        isSendingItems = true; transferCancelled = false; canCancelTransfer = false
        transferProgress = TransferProgressState(title: "正在准备推送相册文件到「\(peer.alias)」…", currentFileIndex: 0, totalFiles: urls.count, fraction: 0.05)
        defer { isSendingItems = false; transferProgress = nil }

        let pairs: [(URL, String)] = urls.enumerated().map { idx, u in
            (u, idx < names.count && !names[idx].isEmpty ? names[idx] : u.lastPathComponent)
        }
        let (fileDTOs, prepared, tempFiles) = await Task.detached(priority: .userInitiated) { () -> ([String: [String: Any]], [(id: String, url: URL)], [URL]) in
            var dtos: [String: [String: Any]] = [:], list: [(String, URL)] = [], temps: [URL] = []
            let videoExts: Set<String> = ["mp4", "mov", "m4v", "webm", "mkv", "avi"]
            for (idx, pair) in pairs.enumerated() {
                autoreleasepool {
                    let origURL = pair.0, rawName = pair.1
                    var effURL = origURL, ext = origURL.pathExtension.lowercased()
                    let isVideo = videoExts.contains(ext)
                    if !isVideo && (ext == "heic" || ext == "heif"),
                       let jpg = UIImage(contentsOfFile: origURL.path)?.jpegData(compressionQuality: 0.94) {
                        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("ls_pick_\(UUID().uuidString).jpg")
                        if (try? jpg.write(to: tmp, options: [.atomic])) != nil { effURL = tmp; ext = "jpg"; temps.append(tmp) }
                    }
                    let sz = FileManager.default.fileSize(at: effURL)
                    guard sz > 0, let digest = LocalVaultStore.streamedFullSHA256(effURL) else { return }
                    let fid = "pick-\(idx)-\(UUID().uuidString.prefix(8))"
                    let stem = URL(fileURLWithPath: rawName).deletingPathExtension().lastPathComponent.nilIfBlank ?? "iPad 壁纸"
                    let finalExt = ext.isEmpty ? "png" : ext
                    let mime = isVideo ? "video/\(finalExt == "mov" ? "quicktime" : "mp4")" : "image/\(finalExt == "jpg" ? "jpeg" : finalExt)"
                    let meta: [String: Any] = ["wallpullTarget": targetMode, "wallpullTitle": stem]
                    dtos[fid] = ["id": fid, "fileName": "\(stem).\(finalExt)", "size": sz, "fileType": mime, "sha256": digest, "metadata": meta]
                    list.append((fid, effURL))
                }
            }
            return (dtos, list, temps)
        }.value
        defer { tempFiles.forEach { try? FileManager.default.removeItem(at: $0) } }
        guard !prepared.isEmpty else { vault.showToast("无法读取所选相册文件", isError: true); return }

        guard let infoObj = runtime.deviceInfoJSON(),
              let prepBody = try? JSONSerialization.data(withJSONObject: ["info": infoObj, "files": fileDTOs]),
              let prepRes = await authedData(peer: peer, path: "/api/localsend/v2/prepare-upload", method: "POST", timeout: 10, body: prepBody, contentType: "application/json")
        else { vault.showToast("推送失败：无法连接「\(peer.alias)」", isError: true); return }

        if prepRes.status == 401 {
            handleUnauthorizedPeer(peer)
            vault.showToast("推送给「\(peer.alias)」需要先验证配对码", isError: true)
            return
        }
        guard prepRes.status == 200, let json = try? JSONSerialization.jsonObject(with: prepRes.data) as? [String: Any],
              let sessionId = json["sessionId"] as? String, let tokenMap = json["files"] as? [String: String] else {
            vault.showToast("推送被「\(peer.alias)」拒绝", isError: true); return
        }

        var activeSid: String? = sessionId
        do {
            for (idx, entry) in prepared.enumerated() {
                guard let tok = tokenMap[entry.id],
                      let upReq = Self.makeRequest(peer: peer, path: "/api/localsend/v2/upload", query: [("sessionId", sessionId), ("fileId", entry.id), ("token", tok)], method: "POST", timeout: 600, contentType: "application/octet-stream", token: authToken(for: peer)) else { continue }
                transferProgress = TransferProgressState(title: "正在推送到「\(peer.alias)」", currentFileIndex: idx + 1, totalFiles: prepared.count, fraction: Double(idx + 1) / Double(prepared.count))
                let (_, upResp) = try await uploadURLSession.upload(for: upReq, fromFile: entry.url)
                if let h = upResp as? HTTPURLResponse, h.statusCode == 401 {
                    await cancelRemoteUploadSession(sessionId, on: peer); handleUnauthorizedPeer(peer)
                    vault.showToast("推送给「\(peer.alias)」需要配对验证", isError: true); return
                }
                if let h = upResp as? HTTPURLResponse, h.statusCode != 200 { throw URLError(.cannotWriteToFile) }
            }
            activeSid = nil; touchPeerAlive(fingerprint: peer.fingerprint); Haptics.notify(.success)
            let msg: String
            if targetMode == "desktop" { msg = "已推给「\(peer.alias)」并设为电脑桌面" }
            else if targetMode == "clipboard" { msg = "已推送到「\(peer.alias)」剪贴板" }
            else { msg = "已将 \(prepared.count) 项相册壁纸推入「\(peer.alias)」壁纸库" }
            vault.showToast(msg)
        } catch {
            if let sid = activeSid { await cancelRemoteUploadSession(sid, on: peer) }
            vault.showToast("推送失败：\(error.localizedDescription)", isError: true)
        }
    }

    private func cancelRemoteUploadSession(_ sid: String, on peer: LocalSendPeer) async {
        _ = await authedData(peer: peer, path: "/api/localsend/v2/cancel", query: [("sessionId", sid)], method: "POST", timeout: 5)
    }

    // MARK: - Peer Table, Heartbeat & Authenticated DHCP IP Migration
    private func rememberEndpoint(_ ep: String) {
        if lastKnownEndpoints.first == ep { return }
        lastKnownEndpoints.removeAll { $0 == ep }; lastKnownEndpoints.insert(ep, at: 0)
        if lastKnownEndpoints.count > 6 { lastKnownEndpoints = Array(lastKnownEndpoints.prefix(6)) }
        UserDefaults.standard.set(lastKnownEndpoints, forKey: "wp_last_peer_endpoints")
    }

    func touchPeerAlive(fingerprint: String) { peerHeartbeatMeta[fingerprint] = (Date(), 0) }
    private func touchPeerAliveByIP(_ ip: String) {
        let now = Date()
        for p in peers where p.ip == ip { peerHeartbeatMeta[p.fingerprint] = (now, 0) }
    }

    private func probeTrustedPeerMigration(_ candidate: LocalSendPeer) {
        let epKey = "\(candidate.fingerprint)@\(candidate.endpointKey)"
        guard !probingEndpoints.contains(epKey), let tok = authToken(for: candidate) else { return }
        probingEndpoints.insert(epKey)
        let session = lanURLSession
        Task { [weak self] in
            defer { self?.probingEndpoints.remove(epKey) }
            guard let req = Self.makeRequest(peer: candidate, path: "/api/localsend/v2/wallpull/catalog", timeout: 3, token: tok),
                  let (_, resp) = try? await session.data(for: req),
                  (resp as? HTTPURLResponse)?.statusCode == 200 else { return }
            self?.upsertPeer(candidate, authVerified: true)
        }
    }

    private func upsertPeer(_ peer: LocalSendPeer, authVerified: Bool = false) {
        var norm = peer; let now = Date(); norm.lastSeen = now
        if !authVerified, runtime.isTrustedFingerprint(norm.fingerprint),
           let ex = peers.first(where: { $0.fingerprint == norm.fingerprint }), ex.ip != norm.ip || ex.port != norm.port {
            probeTrustedPeerMigration(norm); return
        }
        peerHeartbeatMeta[norm.fingerprint] = (now, 0); rememberEndpoint(norm.endpointKey)

        let hasCollision = peers.contains { $0.ip == norm.ip && $0.port == norm.port && $0.fingerprint != norm.fingerprint }
        if !hasCollision, let ex = peers.first(where: { $0.fingerprint == norm.fingerprint }),
           ex.alias == norm.alias, ex.deviceModel == norm.deviceModel, ex.deviceType == norm.deviceType,
           ex.endpointKey == norm.endpointKey, ex.supportsWallPullCatalog == norm.supportsWallPullCatalog { return }

        var updated = peers.filter { !($0.ip == norm.ip && $0.port == norm.port && $0.fingerprint != norm.fingerprint) }
        if let idx = updated.firstIndex(where: { $0.fingerprint == norm.fingerprint }) { updated[idx] = norm } else { updated.append(norm) }
        updated.sort { $0.isWallPullPC != $1.isWallPullPC ? $0.isWallPullPC : $0.alias.localizedCaseInsensitiveCompare($1.alias) == .orderedAscending }
        peers = updated
    }

    private func heartbeatPeersAndEndpoints() async {
        runtime.pruneExpiredSessions()
        var targets: [(scheme: String, ip: String, port: Int)] = [], seen: Set<String> = []
        for p in peers where seen.insert(p.endpointKey).inserted { targets.append((p.scheme, p.ip, p.port)) }
        for ep in lastKnownEndpoints where seen.insert(ep).inserted {
            if let u = URL(string: ep), let host = u.host { targets.append((u.scheme ?? "http", host, u.port ?? Self.wallpullDefaultPort)) }
        }
        if targets.isEmpty { pruneStalePeers(); return }

        let infoData = runtime.deviceInfoData() ?? Data(), myFP = fingerprint, session = lanURLSession
        var okKeys: Set<String> = [], failKeys: Set<String> = []
        await withTaskGroup(of: (String, LocalSendPeer?).self) { group in
            for t in targets {
                let key = "\(t.scheme)://\(t.ip):\(t.port)"
                group.addTask { (key, await Self.probeRegister(scheme: t.scheme, ip: t.ip, port: t.port, timeout: 2.2, infoData: infoData, myFP: myFP, session: session)) }
            }
            for await (key, found) in group {
                if let p = found { okKeys.insert(key); upsertPeer(p) } else { failKeys.insert(key) }
            }
        }
        for p in peers where !okKeys.contains(p.endpointKey) && failKeys.contains(p.endpointKey) {
            let prev = peerHeartbeatMeta[p.fingerprint] ?? (p.lastSeen, 0)
            peerHeartbeatMeta[p.fingerprint] = (prev.lastSeen, prev.missed + 1)
        }
        pruneStalePeers()
    }

    private func pruneStalePeers() {
        let now = Date()
        let stale = Set(peers.compactMap { p -> String? in
            let meta = peerHeartbeatMeta[p.fingerprint] ?? (p.lastSeen, 0), age = now.timeIntervalSince(meta.lastSeen)
            return (age > 120 || (meta.missed >= 3 && age > 25)) ? p.fingerprint : nil
        })
        guard !stale.isEmpty else { return }
        stale.forEach { peerHeartbeatMeta.removeValue(forKey: $0) }
        peers.removeAll { stale.contains($0.fingerprint) }
    }

    // MARK: - POSIX UDP Multicast (239.255.77.88:53417)
    private func startUDPMulticast() {
        isStartingUDP = true
        let wifiIP = Self.detectPhysicalWiFiIPv4(); lastBoundWiFiIP = wifiIP
        let sharedSession = lanURLSession
        DispatchQueue.global(qos: .utility).async { [weak self] in
            guard let self else { return }
            var startFinished = false
            func markStartFinished() {
                guard !startFinished else { return }
                startFinished = true
                Task { @MainActor [weak self] in self?.isStartingUDP = false }
            }
            defer { markStartFinished() }

            let fd = Darwin.socket(AF_INET, SOCK_DGRAM, 0)
            guard fd >= 0 else { return }
            LanSocketIO.setIntOpt(fd, level: SOL_SOCKET, name: SO_REUSEADDR)
            LanSocketIO.setIntOpt(fd, level: SOL_SOCKET, name: SO_REUSEPORT)
            var rxTimeout = timeval(tv_sec: 2, tv_usec: 0)
            setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &rxTimeout, socklen_t(MemoryLayout<timeval>.size))
            guard LanSocketIO.bind(fd, port: Self.wallpullDefaultPort) else { Darwin.close(fd); return }

            self.runtime.setUDPFD(fd)
            defer { if self.runtime.takeUDPFDIfMatches(fd) { Darwin.close(fd) } }

            var mreq = ip_mreq()
            inet_pton(AF_INET, Self.wallpullMulticastIP, &mreq.imr_multiaddr)
            if let wifiIP { inet_pton(AF_INET, wifiIP, &mreq.imr_interface) } else { mreq.imr_interface = in_addr(s_addr: INADDR_ANY.bigEndian) }
            setsockopt(fd, IPPROTO_IP, IP_ADD_MEMBERSHIP, &mreq, socklen_t(MemoryLayout<ip_mreq>.size))
            markStartFinished()

            var buf = [UInt8](repeating: 0, count: 8192)
            while !self.runtime.isStopped && self.runtime.isCurrentUDPFD(fd) {
                var src = sockaddr_in()
                let n = LanSocketIO.withMutSockAddr(&src) { Darwin.recvfrom(fd, &buf, buf.count, 0, $0, &$1) }
                if n < 0 { let e = Darwin.errno; if e == EINTR || e == EAGAIN || e == EWOULDBLOCK { continue }; break }
                if n == 0 { continue }
                guard let info = try? JSONDecoder().decode(LocalSendDeviceInfo.self, from: Data(buf[0..<n])),
                      info.fingerprint != self.runtime.fingerprint, info.isWallPullDevice else { continue }
                let peer = LocalSendPeer(info: info, ip: LanSocketIO.ipString(from: src.sin_addr))
                Task { @MainActor [weak self] in self?.upsertPeer(peer) }
                if info.announce == true {
                    Self.dispatchMulticastPacket(payload: self.runtime.deviceInfoData(announce: false))
                    if let body = self.runtime.deviceInfoData(),
                       let req = Self.makeRequest(peer: peer, path: "/api/localsend/v2/register", method: "POST", timeout: 4, body: body, contentType: "application/json") {
                        Task.detached { _ = try? await sharedSession.data(for: req) }
                    }
                }
            }
        }
    }

    private func sendMulticastAnnouncement(announce: Bool) { Self.dispatchMulticastPacket(payload: runtime.deviceInfoData(announce: announce)) }

    nonisolated private static func dispatchMulticastPacket(payload: Data?) {
        guard let payload else { return }
        DispatchQueue.global(qos: .utility).async {
            let fd = Darwin.socket(AF_INET, SOCK_DGRAM, 0)
            guard fd >= 0 else { return }
            defer { Darwin.close(fd) }
            LanSocketIO.setIntOpt(fd, level: IPPROTO_IP, name: IP_MULTICAST_TTL, value: 2)
            if let wifiIP = detectPhysicalWiFiIPv4() {
                var ifAddr = in_addr()
                if inet_pton(AF_INET, wifiIP, &ifAddr) == 1 { setsockopt(fd, IPPROTO_IP, IP_MULTICAST_IF, &ifAddr, socklen_t(MemoryLayout<in_addr>.size)) }
            }
            var dst = LanSocketIO.makeAddr(port: wallpullDefaultPort, ip: wallpullMulticastIP)
            payload.withUnsafeBytes { ptr in
                guard let base = ptr.baseAddress else { return }
                LanSocketIO.withSockAddr(&dst) { _ = Darwin.sendto(fd, base, payload.count, 0, $0, $1) }
            }
        }
    }

    // MARK: - POSIX TCP HTTP Receiver Server
    private func startHTTPServer() {
        isStartingHTTP = true
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            for port in Self.wallpullPorts {
                let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
                guard fd >= 0 else { continue }
                LanSocketIO.setIntOpt(fd, level: SOL_SOCKET, name: SO_REUSEADDR)
                if LanSocketIO.bind(fd, port: port) && Darwin.listen(fd, 32) == 0 {
                    self.runtime.setHTTP(fd, port: port)
                    Task { @MainActor [weak self] in self?.listeningPort = port; self?.isStartingHTTP = false }
                    self.acceptLoop(serverFD: fd)
                    if self.runtime.takeHTTPFDIfMatches(fd) { Darwin.close(fd) }
                    return
                }
                Darwin.close(fd)
            }
            Task { @MainActor [weak self] in self?.isStartingHTTP = false }
        }
    }

    nonisolated private func acceptLoop(serverFD: Int32) {
        var fatalErrors = 0
        while !runtime.isStopped {
            var clientAddr = sockaddr_in()
            let clientFD = LanSocketIO.withMutSockAddr(&clientAddr) { Darwin.accept(serverFD, $0, &$1) }
            if clientFD < 0 {
                let e = Darwin.errno
                if e == EINTR || e == EAGAIN || e == EWOULDBLOCK { continue }
                if e == EBADF || e == EINVAL { break }
                fatalErrors += 1; if fatalErrors > 16 { break }; continue
            }
            fatalErrors = 0
            LanSocketIO.setIntOpt(clientFD, level: SOL_SOCKET, name: SO_NOSIGPIPE)
            var ioTimeout = timeval(tv_sec: 30, tv_usec: 0)
            setsockopt(clientFD, SOL_SOCKET, SO_RCVTIMEO, &ioTimeout, socklen_t(MemoryLayout<timeval>.size))
            setsockopt(clientFD, SOL_SOCKET, SO_SNDTIMEO, &ioTimeout, socklen_t(MemoryLayout<timeval>.size))
            let remoteIP = LanSocketIO.ipString(from: clientAddr.sin_addr)
            guard httpWorkerLimit.wait(timeout: .now() + 5) == .success else {
                LanSocketIO.sendErr(fd: clientFD, 503, "Server busy")
                Darwin.close(clientFD)
                continue
            }
            let sem = httpWorkerLimit
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                defer { sem.signal() }
                if let self { self.handleClient(fd: clientFD, remoteIP: remoteIP) } else { Darwin.close(clientFD) }
            }
        }
    }

    nonisolated private func handleClient(fd: Int32, remoteIP: String) {
        defer { Darwin.close(fd) }
        guard let head = LanSocketIO.readHTTPHead(fd: fd) else { return }
        if head.invalidContentLength { LanSocketIO.sendErr(fd: fd, 400, "Invalid Content-Length"); return }

        switch (head.method, head.path) {
        case ("GET", "/api/localsend/v2/info"):
            LanSocketIO.sendDeviceInfo(fd: fd, runtime.deviceInfoData())

        case ("POST", "/api/localsend/v2/register"):
            guard let body = LanSocketIO.readBody(fd: fd, head: head, maxBytes: 512 * 1024),
                  let peerInfo = try? JSONDecoder().decode(LocalSendDeviceInfo.self, from: body) else {
                LanSocketIO.sendErr(fd: fd, 400, "Invalid body"); return
            }
            if peerInfo.fingerprint != runtime.fingerprint && peerInfo.isWallPullDevice {
                let peer = LocalSendPeer(info: peerInfo, ip: remoteIP)
                Task { @MainActor [weak self] in self?.upsertPeer(peer) }
            }
            LanSocketIO.sendDeviceInfo(fd: fd, runtime.deviceInfoData())

        case ("POST", "/api/localsend/v2/wallpull/pair"):
            guard let root = LanSocketIO.readJSON(fd: fd, head: head, maxBytes: 256 * 1024),
                  let peerInfo = Self.decodeDeviceInfo(root["info"]), peerInfo.isWallPullDevice, peerInfo.fingerprint != runtime.fingerprint else {
                LanSocketIO.sendErr(fd: fd, 400, "Invalid pairing request", code: "INVALID_REQUEST"); return
            }
            let clientToken = ((root["clientToken"] as? String) ?? "").trimmed
            guard clientToken.count >= 16 else { LanSocketIO.sendErr(fd: fd, 400, "Invalid client token", code: "INVALID_TOKEN"); return }
            switch runtime.verifyPairPin(remoteIP: remoteIP, pin: (root["pin"] as? String) ?? "") {
            case .rateLimited: LanSocketIO.sendErr(fd: fd, 429, "配对尝试过于频繁，请稍后再试", code: "RATE_LIMITED"); return
            case .invalidPin: LanSocketIO.sendErr(fd: fd, 401, "配对码错误", code: "INVALID_PIN"); return
            case .ok: break
            }
            let serverToken = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
            let updatedList = runtime.upsertTrustedPeer(TrustedLanPeerRecord(fingerprint: peerInfo.fingerprint, alias: peerInfo.alias, incomingToken: serverToken, outgoingToken: clientToken))
            let discovered = LocalSendPeer(info: peerInfo, ip: remoteIP, defaultScheme: "http")
            Task { @MainActor [weak self] in self?.persistTrustedPeers(updatedList); self?.upsertPeer(discovered, authVerified: true) }
            let reply = runtime.deviceInfo()
            LanSocketIO.sendJSON(fd: fd, object: ["ok": true, "token": serverToken, "fingerprint": reply.fingerprint, "alias": reply.alias])

        case ("POST", "/api/localsend/v2/prepare-upload"):
            guard runtime.isAuthorizedRequest(headers: head.headers, query: head.query) else { LanSocketIO.sendUnauthorized(fd: fd); return }
            guard let root = LanSocketIO.readJSON(fd: fd, head: head, maxBytes: 4 * 1024 * 1024),
                  let infoDict = root["info"] as? [String: Any], let senderInfo = Self.decodeDeviceInfo(infoDict), senderInfo.isWallPullDevice,
                  let filesDict = root["files"] as? [String: [String: Any]] else {
                LanSocketIO.sendErr(fd: fd, 400, "Invalid body"); return
            }
            if filesDict.isEmpty { LanSocketIO.sendHTTP(fd: fd, status: 204); return }
            if filesDict.values.contains(where: { (($0["size"] as? NSNumber)?.int64Value ?? 0) > Self.maxLanUploadBytes }) {
                LanSocketIO.sendErr(fd: fd, 413, "File exceeds 4 GB limit"); return
            }
            let sessionId = UUID().uuidString
            var sessionFiles: [String: LocalSendRuntimeState.SessionItem] = [:], responseTokens: [String: String] = [:]
            for (fid, fobj) in filesDict {
                let tok = UUID().uuidString, meta = fobj["metadata"] as? [String: Any], sz = (fobj["size"] as? NSNumber)?.int64Value
                sessionFiles[fid] = LocalSendRuntimeState.SessionItem(
                    fileName: (fobj["fileName"] as? String) ?? "wallpaper.png", fileType: (fobj["fileType"] as? String) ?? "application/octet-stream",
                    token: tok, target: (meta?["wallpullTarget"] as? String) ?? "vault", kind: (meta?["wallpullKind"] as? String) ?? "wallpaper",
                    expectedSize: (sz ?? 0) > 0 ? sz : nil, expectedSha256: fobj["sha256"] as? String,
                    title: meta?["wallpullTitle"] as? String, remoteID: meta?["wallpullItemId"] as? String,
                    contentRating: meta?["wallpullContentRating"] as? String, hasSceneLayers: (meta?["wallpullHasSceneLayers"] as? Bool) ?? false
                )
                responseTokens[fid] = tok
            }
            runtime.createSession(id: sessionId, session: LocalSendRuntimeState.UploadSession(senderAlias: (infoDict["alias"] as? String) ?? remoteIP, files: sessionFiles, createdAt: Date()))
            Task { @MainActor [weak self] in self?.touchPeerAliveByIP(remoteIP) }
            LanSocketIO.sendJSON(fd: fd, object: ["sessionId": sessionId, "files": responseTokens])

        case ("POST", "/api/localsend/v2/upload"):
            guard runtime.isAuthorizedRequest(headers: head.headers, query: head.query) else { LanSocketIO.sendUnauthorized(fd: fd); return }
            guard let sid = head.query["sessionId"], let fid = head.query["fileId"], let tok = head.query["token"] else { LanSocketIO.sendErr(fd: fd, 400, "Missing parameters"); return }
            guard let sess = runtime.session(for: sid), let item = sess.files[fid], item.token == tok else { LanSocketIO.sendErr(fd: fd, 403, "Invalid token"); return }
            let expectedSha = item.expectedSha256?.trimmed ?? ""
            if !head.isChunked && head.contentLength == nil && item.expectedSize == nil && expectedSha.isEmpty {
                LanSocketIO.sendErr(fd: fd, 411, "Missing Content-Length or chunked encoding"); return
            }
            let cap = item.target == "clipboard" ? min(Self.maxLanUploadBytes, Self.maxClipboardPushBytes) : Self.maxLanUploadBytes
            if let cl = head.contentLength, cl > cap { LanSocketIO.sendErr(fd: fd, 413, "Payload exceeds limit"); return }

            let tempURL = FileManager.default.temporaryDirectory.appendingPathComponent("ls_rx_\(UUID().uuidString).part")
            defer { try? FileManager.default.removeItem(at: tempURL) }
            guard let streamRes = LanSocketIO.streamToFile(fd: fd, head: head, destURL: tempURL, maxBytes: cap) else {
                LanSocketIO.sendErr(fd: fd, 400, "Upload stream failed or truncated"); return
            }
            if let expectedSize = item.expectedSize, streamRes.written != expectedSize { LanSocketIO.sendErr(fd: fd, 422, "Truncated upload size mismatch"); return }
            if !expectedSha.isEmpty && expectedSha.lowercased() != streamRes.sha256.lowercased() { LanSocketIO.sendErr(fd: fd, 422, "Checksum mismatch"); return }

            let isImg = item.fileType.hasPrefix("image/") || ["png", "jpg", "jpeg", "webp", "gif", "bmp"].contains(item.fileName.lowerPathExt)
            if item.target == "clipboard", isImg {
                guard streamRes.written <= Self.maxClipboardPushBytes else { LanSocketIO.sendErr(fd: fd, 413, "Clipboard image exceeds 100 MB cap"); return }
                if let imgData = try? Data(contentsOf: tempURL) {
                    runtime.completeSessionFile(id: sid, fileId: fid)
                    Task { @MainActor [weak self] in self?.touchPeerAliveByIP(remoteIP); self?.vault?.copyIncomingBytesToClipboard(imgData, fileName: item.fileName, senderAlias: sess.senderAlias) }
                    LanSocketIO.sendHTTP(fd: fd); return
                }
            }

            let cleanExt = String(item.fileName.lowerPathExt.unicodeScalars.filter { CharacterSet.alphanumerics.contains($0) }.prefix(8))
            let copyForImport = FileManager.default.temporaryDirectory.appendingPathComponent("ls_imp_\(UUID().uuidString).\(cleanExt.isEmpty ? "bin" : cleanExt)")
            guard FileManager.default.replaceItem(at: copyForImport, movingFrom: tempURL) else { LanSocketIO.sendErr(fd: fd, 500, "Move failed"); return }
            runtime.completeSessionFile(id: sid, fileId: fid)

            final class ResultBox: @unchecked Sendable {
                private let l = NSLock(); private var v = false
                func setTrue() { l.locked { v = true } }; var value: Bool { l.locked { v } }
            }
            let sem = DispatchSemaphore(value: 0), box = ResultBox()
            Task { @MainActor [weak self] in
                defer { try? FileManager.default.removeItem(at: copyForImport); sem.signal() }
                self?.touchPeerAliveByIP(remoteIP)
                guard let vault = self?.vault else { return }
                if let imported = await vault.importFile(
                    from: copyForImport, suggestedFileName: item.fileName, titleOverride: item.title, sourceDevice: sess.senderAlias,
                    isCutoutHint: item.kind == "cutout", sha256: streamRes.sha256, remoteID: item.remoteID,
                    hasSceneLayers: item.hasSceneLayers, contentRating: item.contentRating
                ) { box.setTrue(); Haptics.notify(.success); vault.showToast("已无损接收来自「\(sess.senderAlias)」：\(imported.title)") }
            }
            if sem.wait(timeout: .now() + 120) == .timedOut {
                LanSocketIO.sendErr(fd: fd, 504, "Import timed out")
            } else if box.value {
                LanSocketIO.sendHTTP(fd: fd)
            } else {
                LanSocketIO.sendErr(fd: fd, 500, "Import failed")
            }

        case ("POST", "/api/localsend/v2/cancel"):
            guard runtime.isAuthorizedRequest(headers: head.headers, query: head.query) else { LanSocketIO.sendUnauthorized(fd: fd); return }
            if let sid = head.query["sessionId"] { runtime.removeSession(id: sid) }
            LanSocketIO.sendHTTP(fd: fd)

        default:
            LanSocketIO.sendErr(fd: fd, 404, "Not Found")
        }
    }

    nonisolated static func detectPhysicalWiFiIPv4() -> String? {
        var ifaddr: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&ifaddr) == 0, let first = ifaddr else { return nil }
        defer { freeifaddrs(ifaddr) }
        var fallback: String?, ptr: UnsafeMutablePointer<ifaddrs>? = first
        while let cur = ptr {
            let name = String(cString: cur.pointee.ifa_name), flags = Int32(cur.pointee.ifa_flags)
            if (flags & IFF_UP) != 0, (flags & IFF_LOOPBACK) == 0, let addr = cur.pointee.ifa_addr, addr.pointee.sa_family == UInt8(AF_INET) {
                var host = [CChar](repeating: 0, count: Int(NI_MAXHOST))
                getnameinfo(addr, socklen_t(addr.pointee.sa_len), &host, socklen_t(host.count), nil, 0, NI_NUMERICHOST)
                let ip = String(cString: host)
                if !name.hasPrefix("utun"), !ip.hasPrefix("198.18."), !ip.hasPrefix("198.19."), !ip.hasPrefix("169.254."), !ip.hasPrefix("127.") {
                    if name == "en0" { return ip }
                    if fallback == nil { fallback = ip }
                }
            }
            ptr = cur.pointee.ifa_next
        }
        return fallback
    }
}
