/**
 * 会中实时音视频（M2）
 *
 * 入会流程：向 meet-service 申请 LiveKit 令牌 → room.connect → 发布麦克风。
 * 后端/LiveKit 不可用时降级为本地演示（mode = fallback），页面继续渲染演示宫格。
 */
import { useCallback, useEffect, useRef, useState } from 'react';
import { Room, RoomEvent, Track } from 'livekit-client';
import { joinMeeting } from '../api/meetings';
import { msg } from '../i18n/core';
import {
  bindRoomEvents,
  createMeetingRoom,
  snapshotParticipants,
  type RoomParticipantView,
} from './livekitClient';

export type MeetingRoomMode = 'connecting' | 'live' | 'fallback';
export type MeetingRoomPhase = 'idle' | 'connecting' | 'connected' | 'reconnecting' | 'disconnected';

export type MeetingDeviceKind = 'audioinput' | 'videoinput';

export interface MeetingDevices {
  microphones: MediaDeviceInfo[];
  cameras: MediaDeviceInfo[];
}

interface Options {
  meetingId: string;
  /** 会议加载完成且为线上会议时启用 */
  enabled: boolean;
  /** 主持人用户 ID：用于接收“请求停止共享”的数据包 */
  hostId?: string;
  onNotice?: (message: string) => void;
}

/** 屏幕共享能力探测：Tauri WKWebView 等环境可能不支持 getDisplayMedia */
export function supportsScreenShare(): boolean {
  return typeof navigator !== 'undefined' && !!navigator.mediaDevices?.getDisplayMedia;
}

const errorText = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** 设备不存在/不可用（区别于权限被拒绝） */
function isDeviceMissing(error: unknown): boolean {
  return (
    error instanceof DOMException &&
    (error.name === 'NotFoundError' ||
      error.name === 'DevicesNotFoundError' ||
      error.name === 'OverconstrainedError')
  );
}

export function useMeetingRoom({ meetingId, enabled, hostId, onNotice }: Options) {
  const [mode, setMode] = useState<MeetingRoomMode>('fallback');
  const [phase, setPhase] = useState<MeetingRoomPhase>('idle');
  const [error, setError] = useState('');
  const [participants, setParticipants] = useState<RoomParticipantView[]>([]);
  const [micOn, setMicOn] = useState(false);
  const [camOn, setCamOn] = useState(false);
  /** null = 尚未尝试/未知；false = 确认无可用设备（按钮禁用） */
  const [micAvailable, setMicAvailable] = useState<boolean | null>(null);
  const [camAvailable, setCamAvailable] = useState<boolean | null>(null);
  const [screenSharing, setScreenSharing] = useState(false);
  const [audioBlocked, setAudioBlocked] = useState(false);
  const [devices, setDevices] = useState<MeetingDevices>({ microphones: [], cameras: [] });

  const roomRef = useRef<Room | null>(null);
  const noticeRef = useRef(onNotice);
  noticeRef.current = onNotice;
  const hostIdRef = useRef(hostId);
  hostIdRef.current = hostId;

  const syncView = useCallback(() => {
    const room = roomRef.current;
    if (!room) return;
    setParticipants(snapshotParticipants(room));
    setAudioBlocked(!room.canPlaybackAudio);
    setMicOn(room.localParticipant.isMicrophoneEnabled);
    setCamOn(room.localParticipant.isCameraEnabled);
    setScreenSharing(room.localParticipant.isScreenShareEnabled);
  }, []);

  const refreshDevices = useCallback(async () => {
    if (!navigator.mediaDevices?.enumerateDevices) return;
    try {
      const list = await navigator.mediaDevices.enumerateDevices();
      setDevices({
        microphones: list.filter((d) => d.kind === 'audioinput'),
        cameras: list.filter((d) => d.kind === 'videoinput'),
      });
    } catch {
      /* 设备枚举失败不影响通话 */
    }
  }, []);

  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    let unbind: (() => void) | null = null;

    setMode('connecting');
    setPhase('connecting');
    setError('');

    void (async () => {
      try {
        const ticket = await joinMeeting(meetingId);
        if (disposed) return;

        const room = createMeetingRoom();
        roomRef.current = room;
        unbind = bindRoomEvents(room, syncView);
        room.on(RoomEvent.Reconnecting, () => setPhase('reconnecting'));
        room.on(RoomEvent.Reconnected, () => {
          setPhase('connected');
          syncView();
        });
        room.on(RoomEvent.Disconnected, () => {
          if (disposed) return;
          setPhase('disconnected');
          setMode('fallback');
          setParticipants([]);
          noticeRef.current?.(msg('meeting.room.disconnected'));
        });
        // 主持人请求停止共享（Data Packet 仅接受主持人身份）
        room.on(RoomEvent.DataReceived, (payload, participant) => {
          if (!participant || participant.identity !== hostIdRef.current) return;
          try {
            const message = JSON.parse(new TextDecoder().decode(payload)) as { type?: string };
            if (message.type !== 'stop-screen-share') return;
            if (!room.localParticipant.isScreenShareEnabled) return;
            void room.localParticipant.setScreenShareEnabled(false).then(() => {
              syncView();
              noticeRef.current?.(msg('meeting.room.hostStoppedShare'));
            });
          } catch {
            /* 非本协议数据包，忽略 */
          }
        });

        await room.connect(ticket.url, ticket.token);
        if (disposed) {
          await room.disconnect();
          return;
        }

        setPhase('connected');
        setMode('live');
        try {
          await room.localParticipant.setMicrophoneEnabled(true);
          setMicAvailable(true);
        } catch (e) {
          if (isDeviceMissing(e)) {
            setMicAvailable(false);
            noticeRef.current?.(msg('meeting.room.micMissingJoin'));
          } else {
            noticeRef.current?.(msg('meeting.room.micDeniedJoin'));
          }
        }
        syncView();
        void refreshDevices();
      } catch (e) {
        if (disposed) return;
        setMode('fallback');
        setPhase('idle');
        setError(errorText(e));
        noticeRef.current?.(msg('meeting.room.liveFailedDemo'));
      }
    })();

    return () => {
      disposed = true;
      unbind?.();
      const room = roomRef.current;
      roomRef.current = null;
      if (room) void room.disconnect();
    };
  }, [meetingId, enabled, syncView, refreshDevices]);

  // 设备热插拔：重新枚举（仅在实时通话时展示选择器）
  useEffect(() => {
    if (mode !== 'live' || !navigator.mediaDevices?.addEventListener) return;
    const media = navigator.mediaDevices;
    const handler = () => void refreshDevices();
    media.addEventListener('devicechange', handler);
    return () => media.removeEventListener('devicechange', handler);
  }, [mode, refreshDevices]);

  const enableAudio = useCallback(async () => {
    const room = roomRef.current;
    if (!room) return;
    try {
      await room.startAudio();
      setAudioBlocked(!room.canPlaybackAudio);
    } catch {
      noticeRef.current?.(msg('meeting.room.audioUnlockFailed'));
    }
  }, []);

  const toggleMic = useCallback(async () => {
    const room = roomRef.current;
    if (!room) return;
    if (micAvailable === false) {
      noticeRef.current?.(msg('meeting.room.micNotDetected'));
      return;
    }
    try {
      await room.localParticipant.setMicrophoneEnabled(!room.localParticipant.isMicrophoneEnabled);
      setMicAvailable(true);
      syncView();
      void refreshDevices();
    } catch (e) {
      if (isDeviceMissing(e)) {
        setMicAvailable(false);
        syncView();
        noticeRef.current?.(msg('meeting.room.micNotDetected'));
      } else {
        noticeRef.current?.(msg('meeting.room.micToggleFailed', { reason: errorText(e) }));
      }
    }
  }, [micAvailable, refreshDevices, syncView]);

  const toggleCam = useCallback(async () => {
    const room = roomRef.current;
    if (!room) return;
    if (camAvailable === false) {
      noticeRef.current?.(msg('meeting.room.camNotDetected'));
      return;
    }
    try {
      await room.localParticipant.setCameraEnabled(!room.localParticipant.isCameraEnabled);
      setCamAvailable(true);
      syncView();
      void refreshDevices();
    } catch (e) {
      if (isDeviceMissing(e)) {
        setCamAvailable(false);
        syncView();
        noticeRef.current?.(msg('meeting.room.camNotDetected'));
      } else {
        noticeRef.current?.(msg('meeting.room.camToggleFailed', { reason: errorText(e) }));
      }
    }
  }, [camAvailable, refreshDevices, syncView]);

  /** 开始/停止共享屏幕；同一会议只允许一个共享者 */
  const toggleScreenShare = useCallback(async () => {
    const room = roomRef.current;
    if (!room) return;
    if (!supportsScreenShare()) {
      noticeRef.current?.(msg('meeting.room.shareUnsupportedOpen'));
      return;
    }
    const enabled = room.localParticipant.isScreenShareEnabled;
    if (!enabled) {
      const occupied = [...room.remoteParticipants.values()].some((participant) => {
        const publication = participant.getTrackPublication(Track.Source.ScreenShare);
        return !!publication && !publication.isMuted;
      });
      if (occupied) {
        noticeRef.current?.(msg('meeting.room.shareOccupied'));
        return;
      }
    }
    try {
      await room.localParticipant.setScreenShareEnabled(!enabled, { audio: true });
      syncView();
      if (enabled) {
        noticeRef.current?.(msg('meeting.room.shareStopped'));
      } else {
        const sharedAudio = room.localParticipant.getTrackPublication(Track.Source.ScreenShareAudio);
        noticeRef.current?.(
          sharedAudio
            ? msg('meeting.room.shareStarted')
            : msg('meeting.room.shareStartedNoAudio'),
        );
      }
    } catch (e) {
      // 用户在系统共享栏取消：不提示错误
      if (e instanceof DOMException && e.name === 'NotAllowedError') return;
      noticeRef.current?.(msg('meeting.room.shareFailed', { reason: errorText(e) }));
    }
  }, [syncView]);

  /** 主持人请求指定成员停止共享 */
  const requestStopShare = useCallback(async (identity: string) => {
    const room = roomRef.current;
    if (!room) return;
    try {
      const payload = new TextEncoder().encode(JSON.stringify({ type: 'stop-screen-share' }));
      await room.localParticipant.publishData(payload, {
        reliable: true,
        destinationIdentities: [identity],
      });
      noticeRef.current?.(msg('meeting.room.stopShareRequested'));
    } catch (e) {
      noticeRef.current?.(msg('meeting.room.requestFailed', { reason: errorText(e) }));
    }
  }, []);

  const switchDevice = useCallback(async (kind: MeetingDeviceKind, deviceId: string) => {
    const room = roomRef.current;
    if (!room) return;
    try {
      await room.switchActiveDevice(kind, deviceId);
      noticeRef.current?.(
        kind === 'audioinput'
          ? msg('meeting.room.switchedMic')
          : msg('meeting.room.switchedCam'),
      );
    } catch (e) {
      noticeRef.current?.(msg('meeting.room.deviceSwitchFailed', { reason: errorText(e) }));
    }
  }, []);

  const leave = useCallback(async () => {
    const room = roomRef.current;
    roomRef.current = null;
    setParticipants([]);
    setScreenSharing(false);
    setMode('fallback');
    setPhase('idle');
    if (room) {
      try {
        await room.disconnect();
      } catch {
        /* 离开失败不阻塞关闭窗口 */
      }
    }
  }, []);

  return {
    mode,
    phase,
    error,
    participants,
    micOn,
    camOn,
    micAvailable,
    camAvailable,
    screenSharing,
    screenShareSupported: supportsScreenShare(),
    audioBlocked,
    devices,
    enableAudio,
    toggleMic,
    toggleCam,
    toggleScreenShare,
    requestStopShare,
    switchDevice,
    refreshDevices,
    leave,
  };
}
