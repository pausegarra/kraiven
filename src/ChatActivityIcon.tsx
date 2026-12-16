import { CircleCheck, LoaderCircle, MessageCircleQuestion } from 'lucide-react'
import type { ChatActivity } from './chat-activity'

const icons = {
  working: { Icon: LoaderCircle, label: 'Working' },
  unread: { Icon: CircleCheck, label: 'Unread result' },
  attention: { Icon: MessageCircleQuestion, label: 'Waiting for your response' },
}

export function ChatActivityIcon({ activity }: { activity: ChatActivity }) {
  const { Icon, label } = icons[activity]
  return <i className={`chat-activity ${activity}`} role="img" aria-label={label} title={label}>
    <Icon size={15} aria-hidden="true" className={activity === 'working' ? 'turn-spinner' : undefined}/>
  </i>
}
