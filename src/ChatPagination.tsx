import { ChevronLeft, ChevronRight } from 'lucide-react'
import type { Chat } from './api'

export const chatsPerPage = 12

export function paginateChats(chats: Chat[], requested: number) {
  const page = Math.min(requested, Math.max(0, Math.ceil(chats.length / chatsPerPage) - 1))
  const offset = page * chatsPerPage
  return { page, offset, total: chats.length, items: chats.slice(offset, offset + chatsPerPage) }
}

export function ChatPagination({ label, page, offset, total, onPage }: {
  label: string
  page: number
  offset: number
  total: number
  onPage: (page: number) => void
}) {
  if (total <= chatsPerPage) return null
  return <nav className="chat-pagination" aria-label={label}>
    <button className="icon-btn" type="button" aria-label="Previous chat page" title="Previous page"
      disabled={page === 0} onClick={() => onPage(page - 1)}><ChevronLeft size={15}/></button>
    <span role="status">{offset + 1}–{Math.min(offset + chatsPerPage, total)} of {total}</span>
    <button className="icon-btn" type="button" aria-label="Next chat page" title="Next page"
      disabled={offset + chatsPerPage >= total} onClick={() => onPage(page + 1)}><ChevronRight size={15}/></button>
  </nav>
}
