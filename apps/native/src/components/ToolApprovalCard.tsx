/**
 * The agentic loop's approval gate — one card per tool call waiting on
 * the user, rendered in the chat scroll area. A click answers through
 * `askToolRespond` (fire-and-forget) and `onDone` retires the card
 * optimistically: a failed invoke leaves the server-side pending until
 * the run ends, which the run's terminal `idle` already clears here.
 */
import { WrenchIcon } from '@marvis/ui';
import { askToolRespond } from '@/lib/commands';
import {
  BTN_DANGER,
  BTN_OUTLINE,
  BTN_PRIMARY,
  BTN_SM,
  NUM,
  cn,
} from '@/lib/classes';

/** One pending approval — the `ask:tool` payload folded with its run
 *  (the generation `askToolRespond` keys the pending entry on). */
export interface PendingTool {
  call_id: string;
  tool: string;
  summary: string;
  run?: number;
}

export const ToolApprovalCard = ({
  pending,
  onDone,
}: {
  pending: PendingTool;
  onDone: (callId: string) => void;
}) => {
  const decide = (decision: 'allow_once' | 'always' | 'deny') => {
    // `run` keys the server-side pending — a runless payload can't be
    // answered, but the card still retires (its pending dies with the
    // run anyway, same as a failed invoke).
    if (pending.run != null) {
      void askToolRespond(pending.run, pending.call_id, decision).catch(
        () => {},
      );
    }
    onDone(pending.call_id);
  };

  return (
    <div className='rounded-xl border border-border bg-surface/60 px-3.5 py-3'>
      <div className='flex items-center gap-1.5 text-[12.5px]'>
        <WrenchIcon className='size-3.5 text-accent' />
        <span className='font-semibold'>{pending.tool}</span>
        <span className='text-muted-foreground'>wants to run</span>
      </div>
      <pre
        className={cn(
          NUM,
          'mt-2 max-h-28 overflow-y-auto rounded-lg bg-input-well px-2.5 py-2',
          'text-[11px] leading-relaxed wrap-break-word whitespace-pre-wrap text-muted-foreground',
        )}>
        {pending.summary}
      </pre>
      <div className='mt-2.5 flex items-center gap-1.5'>
        <button
          type='button'
          className={cn(BTN_SM, BTN_PRIMARY)}
          onClick={() => decide('allow_once')}>
          Allow once
        </button>
        <button
          type='button'
          className={cn(BTN_SM, BTN_OUTLINE)}
          onClick={() => decide('always')}>
          Always allow
        </button>
        <button
          type='button'
          className={cn(BTN_SM, BTN_OUTLINE, BTN_DANGER)}
          onClick={() => decide('deny')}>
          Deny
        </button>
      </div>
    </div>
  );
};
