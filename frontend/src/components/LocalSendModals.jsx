import { useState } from 'react'
import { ArrowsClockwise, X } from '@phosphor-icons/react'
import ModalShell from './ui/ModalShell.jsx'
import OtpPinInput from './ui/OtpPinInput.jsx'

export default function LocalSendModals({
  peerPickerState, onClosePeerPicker, onPickPeer, onRefreshPeers, peers = [],
  pairingPromptState, onClosePairing, onChangePin, onSubmitPin,
}) {
  const [localError, setLocalError] = useState('')
  const effectiveError = pairingPromptState?.error || localError

  return (
    <>
      <ModalShell
        open={Boolean(peerPickerState)} onClose={onClosePeerPicker} priority={85} variant="compact" ariaLabel="选择接收设备"
        backdropClassName="z-85 bg-black/42 p-5 backdrop-blur-[3px]"
        panelClassName="w-full max-w-sm rounded-[22px] border border-base-300/85 bg-base-100 p-5 shadow-2xl"
      >
        <div className="mb-3.5 flex items-center justify-between">
          <h3 className="text-sm font-semibold">选择接收设备</h3>
          <button type="button" className="btn btn-xs btn-ghost h-7 w-7 min-w-0 rounded-full p-0" aria-label="关闭选择设备" onClick={onClosePeerPicker}><X size={14} weight="bold" /></button>
        </div>
        {peers.length > 0 ? (
          <div className="space-y-2">
            {peers.map(peer => (
              <button key={peer.fingerprint} type="button" className="flex w-full items-center justify-between rounded-xl border border-base-300/75 bg-base-200/45 px-3.5 py-2.5 text-left transition hover:border-primary/50 hover:bg-primary/8" onClick={() => onPickPeer?.(peer)}>
                <div className="min-w-0">
                  <p className="truncate text-sm font-medium">{peer.alias}</p>
                  <p className="tabular-nums text-xs text-base-content/68">{peer.ip}:{peer.port}</p>
                </div>
                <span className={`badge badge-sm ${peer.isWallpullIpad ? 'badge-primary' : 'badge-ghost'}`}>
                  {peer.isWallpullIpad ? 'WallPull iPad' : (peer.deviceModel || 'WallPull')}
                </span>
              </button>
            ))}
          </div>
        ) : (
          <div className="flex flex-col items-center gap-3 rounded-xl border border-base-300/70 bg-base-200/35 px-4 py-6 text-center">
            <p className="text-xs text-base-content/70">暂未发现在线接收设备，请确认平板与电脑在同一局域网。</p>
            {onRefreshPeers ? (
              <button type="button" className="btn btn-xs wp-action-btn gap-1.5" onClick={onRefreshPeers}>
                <ArrowsClockwise size={13} weight="bold" />重新扫描
              </button>
            ) : null}
          </div>
        )}
      </ModalShell>

      <ModalShell
        open={Boolean(pairingPromptState)} onClose={() => { setLocalError(''); onClosePairing?.() }} priority={88} variant="compact"
        dismissible={!pairingPromptState?.submitting} asForm ariaLabel="设备配对验证"
        backdropClassName="z-90 bg-black/46 p-5 backdrop-blur-[3px]"
        panelClassName="w-full max-w-sm rounded-[22px] border border-base-300/85 bg-base-100 p-5 shadow-2xl"
        onSubmit={e => {
          e.preventDefault()
          if (!pairingPromptState || pairingPromptState.submitting) return
          const clean = pairingPromptState.pin.replace(/\D/g, '').slice(0, 4)
          if (clean.length !== 4) {
            setLocalError('请输入完整的 4 位数字配对码')
            return
          }
          setLocalError('')
          onSubmitPin?.(clean)
        }}
      >
        {pairingPromptState ? (
          <>
            <div className="mb-3 flex items-center justify-between">
              <h3 className="text-sm font-semibold">配对「{pairingPromptState.peerAlias}」</h3>
              <button type="button" className="btn btn-xs btn-ghost h-7 w-7 min-w-0 rounded-full p-0" aria-label="取消配对" disabled={pairingPromptState.submitting} onClick={() => { setLocalError(''); onClosePairing?.() }}><X size={14} weight="bold" /></button>
            </div>
            <p className="mb-4 text-center text-xs text-base-content/70">输入平板「局域网传图」中显示的 4 位配对码</p>
            <OtpPinInput
              length={4} label="跨端配对码" value={pairingPromptState.pin} error={effectiveError}
              verified={Boolean(pairingPromptState.verified)} verifiedLabel="已配对"
              disabled={pairingPromptState.submitting || Boolean(pairingPromptState.verified)} autoFocus
              onChange={(pin, preserveError) => { if (!preserveError && localError) setLocalError(''); onChangePin?.(pin, preserveError) }}
              onComplete={cleanPin => { if (!pairingPromptState.submitting && !pairingPromptState.verified) { setLocalError(''); onSubmitPin?.(cleanPin) } }}
            />
            {effectiveError && !pairingPromptState.verified ? <p role="alert" aria-live="assertive" className="mt-2 text-center text-xs font-medium text-error">{effectiveError}</p> : null}
            {!pairingPromptState.verified ? (
              <div className="mt-4 flex items-center justify-end gap-2">
                <button type="button" className="btn btn-ghost btn-sm" disabled={pairingPromptState.submitting} onClick={() => { setLocalError(''); onClosePairing?.() }}>取消</button>
                <button type="submit" className="btn btn-primary btn-sm" disabled={pairingPromptState.submitting}>
                  {pairingPromptState.submitting ? <span className="loading loading-spinner loading-xs" /> : null}确认配对
                </button>
              </div>
            ) : null}
          </>
        ) : null}
      </ModalShell>
    </>
  )
}
