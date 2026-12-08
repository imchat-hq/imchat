/**
 * LiveKit 客户端封装（M2）
 *
 * 只负责 Room 的创建、事件绑定与“参与者 → 视图状态”的映射；
 * React 状态由 useMeetingRoom 维护，页面不直接依赖 LiveKit 事件细节。
 */
import {
  ConnectionQuality,
  Room,
  RoomEvent,
  Track,
  VideoPresets,
  type Participant,
  type TrackPublication,
} from 'livekit-client';

/** 宫格/成员列表使用的参与者视图 */
export interface RoomParticipantView {
  identity: string;
  name: string;
  isLocal: boolean;
  micOn: boolean;
  camOn: boolean;
  speaking: boolean;
  quality: ConnectionQuality;
  /** 已订阅的摄像头轨道；无轨道或已静音时为 undefined */
  videoTrack?: Track;
  /** 已订阅的屏幕共享轨道 */
  screenTrack?: Track;
  /** 远端音频轨道（麦克风 + 共享音频），由页面挂到 <audio> 播放 */
  audioTracks: Track[];
}

export function createMeetingRoom(): Room {
  return new Room({
    adaptiveStream: true,
    dynacast: true,
    // 摄像头优先以 1080p 采集（设备不支持时由浏览器按 ideal 自动回退）
    videoCaptureDefaults: {
      resolution: VideoPresets.h1080.resolution,
    },
    publishDefaults: {
      // 摄像头 1080p 对应 3Mbps / 30fps；仍保留 simulcast，弱网可自动降层
      videoEncoding: { maxBitrate: 3_000_000, maxFramerate: 30 },
      // 屏幕共享只发一档高码率流：默认会额外发半分辨率 simulcast 层，
      // 观看端按窗口尺寸自适应时可能选中低层，导致共享文字发虚。
      screenShareSimulcastLayers: [],
      screenShareEncoding: { maxBitrate: 4_000_000, maxFramerate: 15 },
    },
  });
}

function publicationOf(
  participant: Participant,
  source: Track.Source,
): TrackPublication | undefined {
  return participant.getTrackPublication(source);
}

function videoOf(participant: Participant, source: Track.Source): Track | undefined {
  const publication = publicationOf(participant, source);
  if (!publication || publication.isMuted) return undefined;
  return publication.track;
}

export function snapshotParticipants(room: Room): RoomParticipantView[] {
  const all: Participant[] = [room.localParticipant, ...room.remoteParticipants.values()];
  return all.map((participant) => {
    const isLocal = participant === room.localParticipant;
    const mic = publicationOf(participant, Track.Source.Microphone);
    const audioTracks: Track[] = [];
    if (!isLocal) {
      for (const source of [Track.Source.Microphone, Track.Source.ScreenShareAudio]) {
        const publication = publicationOf(participant, source);
        if (publication?.track && !publication.isMuted) audioTracks.push(publication.track);
      }
    }
    return {
      identity: participant.identity,
      name: participant.name || participant.identity,
      isLocal,
      micOn: !!mic && !mic.isMuted,
      camOn: participant.isCameraEnabled,
      speaking: participant.isSpeaking,
      quality: participant.connectionQuality,
      videoTrack: videoOf(participant, Track.Source.Camera),
      screenTrack: videoOf(participant, Track.Source.ScreenShare),
      audioTracks,
    };
  });
}

/**
 * 绑定会中所有影响视图的事件；返回解绑函数。
 * 事件只触发 sync，具体状态从 room 快照读取，避免维护增量状态。
 */
export function bindRoomEvents(room: Room, sync: () => void): () => void {
  const off: Array<() => void> = [];
  const on = (event: RoomEvent) => {
    room.on(event, sync);
    off.push(() => room.off(event, sync));
  };

  on(RoomEvent.Connected);
  on(RoomEvent.ParticipantConnected);
  on(RoomEvent.ParticipantDisconnected);
  on(RoomEvent.ParticipantNameChanged);
  on(RoomEvent.TrackPublished);
  on(RoomEvent.TrackUnpublished);
  on(RoomEvent.TrackSubscribed);
  on(RoomEvent.TrackUnsubscribed);
  on(RoomEvent.TrackMuted);
  on(RoomEvent.TrackUnmuted);
  on(RoomEvent.LocalTrackPublished);
  on(RoomEvent.LocalTrackUnpublished);
  on(RoomEvent.ActiveSpeakersChanged);
  on(RoomEvent.ConnectionQualityChanged);
  on(RoomEvent.AudioPlaybackStatusChanged);

  return () => {
    for (const dispose of off) dispose();
  };
}
