/**
 * The card's history section — one chronological list of `sessions`
 * rows (chats + meetings). A chat row resumes that session and lands on
 * the Chat section; a listen row opens the finished document (or the
 * live capture when the session is still open). The list re-reads on
 * `listen:state`, on an ask run finishing (`ask:state{idle}`), and on a
 * generated session title landing (`sessions:changed`) — the mutations
 * that change it while the card is up.
 */
import { useEffect, useState } from 'react';
import {
  MessageSquareTextIcon,
  MicAudioLinesIcon,
  RotateCcwClockIcon,
  Trash2Icon,
} from '@marvis/ui';
import {
  sessionDelete,
  sessionList,
  sessionResume,
  type Session,
} from '@/lib/commands';
import {
  EV_ASK_STATE,
  EV_LISTEN_STATE,
  EV_SESSIONS_CHANGED,
  useTauriEvent,
  type ListenStatePayload,
} from '@/lib/events';
import type { AskActivity } from '@/lib/bar-state';
import { CHIP, ICON_BTN, NUM, PANEL_BODY, cn } from '@/lib/classes';
import { CardHeader } from '@/components/shared/CardHeader';
import { ConfirmButton } from '@/components/shared/ConfirmButton';
import { relTime, type ListenViewing } from '@/components/listen/model';
import { EmptyState } from '@/components/shared/EmptyState';

/** The last-fetched list, kept across mounts. The card's opening height
 *  is reported within milliseconds of the section mounting — a list that
 *  only exists after the async `sessionList` roundtrip measures as
 *  header-only first, so the window grows to the band floor and then
 *  grows AGAIN when the rows land (the pill→history rubber-band).
 *  Seeding from the cache makes the first measurement carry the real
 *  content height; the refresh corrects any staleness a frame later. */
let cache: Session[] | null = null;

/** Warms the module cache — the bar calls this once at startup so even
 *  the first history open of a session paints complete rows. */
export const warmSessionCache = () => {
  void sessionList()
    .then((list) => {
      cache = list;
    })
    .catch(() => {});
};

/** List chats and meetings, refreshing on session activity and title changes.
 *  Chat rows resume before navigation — resuming a session whose run is
 *  still live re-attaches its stream via `ask_runs` (the run keeps
 *  writing to it; ending a session never kills the stream).
 *  Failed list, resume, or delete requests leave the current view in place. */
export const HistorySection = ({
  enterMotion = true,
  onOpenChat,
  onOpenListen,
  onBack,
}: {
  /** Section-switch enter fade — false when this mount rides the card's
   *  opening morph. Captured at mount (see ChatSection). */
  enterMotion?: boolean;
  onOpenChat: () => void;
  /** `null` = the live session (still-open listen row) → live view. */
  onOpenListen: (v: ListenViewing | null) => void;
  /** Leaves the section — collapses the card back to the capsule. */
  onBack: () => void;
}) => {
  const [enter] = useState(enterMotion);
  const [sessions, setSessions] = useState<Session[] | null>(cache);
  const refresh = () => {
    void sessionList()
      .then((list) => {
        cache = list;
        setSessions(list);
      })
      .catch(() => {});
  };
  useEffect(refresh, []);
  // A listen session starting/stopping changes the list live.
  useTauriEvent<ListenStatePayload>(EV_LISTEN_STATE, refresh);
  useTauriEvent<{ state: AskActivity }>(EV_ASK_STATE, (p) => {
    if (p.state === 'idle') refresh();
  });
  // A generated title lands after the run's `idle` — re-read to swap
  // the first-question fallback for it.
  useTauriEvent<{ id: number }>(EV_SESSIONS_CHANGED, refresh);

  const openRow = (s: Session) => {
    if (s.kind === 'ask') {
      void sessionResume(s.id)
        .then((ok) => {
          if (ok) onOpenChat();
        })
        .catch(() => {});
      return;
    }
    onOpenListen(
      s.ended_at === null
        ? null // live session → live view
        : {
            id: s.id,
            startedAt: s.started_at,
            endedAt: s.ended_at,
            audioFile: s.audio_file,
            stt: s.stt,
          },
    );
  };

  const removeRow = (s: Session) => {
    void sessionDelete(s.id)
      .then(() =>
        setSessions((prev) => {
          const next = prev?.filter((x) => x.id !== s.id) ?? prev;
          cache = next;
          return next;
        }),
      )
      .catch(() => {});
  };

  return (
    // Remounts per section switch — the enter fade replays (see
    // ChatSection).
    <div
      className={cn(
        'flex min-h-0 flex-1 flex-col',
        enter && 'animate-fade-in',
      )}>
      {/* Back on the left — the header doubles as the card's drag
          region. This section drops the shared input row: it's a
          picker, not a chat surface. */}
      <CardHeader
        title='History'
        onBack={onBack}
      />
      <div
        data-card-scroll
        className={PANEL_BODY}>
        <div
          data-card-content
          className='flow-root'>
          {sessions === null ? null : sessions.length === 0 ? (
            <EmptyState
              icon={RotateCcwClockIcon}
              title='No History Yet'
              description='Ask Marvis or start listening.'
            />
          ) : (
            sessions.map((s) => {
              const sessionOpen = s.ended_at === null;
              const liveRow = s.kind === 'listen' && sessionOpen;
              return (
                <div
                  key={s.id}
                  className={cn(
                    'group/row -mx-1.5 flex items-center gap-2 rounded-lg px-1.5 py-1.5 transition-colors',
                    'cursor-pointer hover:bg-fg-soft',
                  )}
                  onClick={() => openRow(s)}>
                  {s.kind === 'listen' ? (
                    <MicAudioLinesIcon className='size-4 flex-none text-muted-foreground' />
                  ) : (
                    <MessageSquareTextIcon className='size-4 flex-none text-muted-foreground' />
                  )}
                  <span className='min-w-0 flex-1 truncate text-sm'>
                    {s.title ?? (s.kind === 'listen' ? 'Meeting' : 'Chat')}
                  </span>
                  {liveRow && (
                    <span className={cn(CHIP, 'border-accent/40 text-accent')}>
                      Live
                    </span>
                  )}
                  <span
                    className={cn(
                      NUM,
                      'flex-none text-[10px] text-muted-foreground',
                    )}>
                    {relTime(s.last_active_at)}
                  </span>
                  {!sessionOpen && (
                    <ConfirmButton
                      aria-label='Delete session'
                      onConfirm={() => removeRow(s)}
                      className={cn(
                        ICON_BTN,
                        'size-5 opacity-0 group-hover/row:opacity-100 focus-visible:opacity-100',
                      )}>
                      <Trash2Icon className='size-3' />
                    </ConfirmButton>
                  )}
                </div>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
};
