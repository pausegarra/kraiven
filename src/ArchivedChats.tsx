import { useId, useState } from 'react'
import type { ReactNode } from 'react'
import { Archive, ArchiveRestore } from 'lucide-react'
import type { Chat } from './api'
import { ChatPagination, paginateChats } from './ChatPagination'

export function ArchivedChats({ chats, renderChat, restore }: {
  chats: Chat[]
  renderChat: (chat: Chat) => ReactNode
  restore: (chat: Chat) => void
}) {
  const titleId = useId()
  const [query, setQuery] = useState('')
  const [page, setPage] = useState(0)
  const term = query.trim().toLowerCase()
  const matches = term ? chats.filter(chat => chat.title.toLowerCase().includes(term)) : chats
  const listing = paginateChats(matches, page)

  return <section className="project-archives" aria-labelledby={titleId}>
    <h2 id={titleId}><Archive size={16}/> Archived chats <span>{chats.length}</span></h2>
    {!chats.length ? <p className="muted">No archived chats.</p> : <>
      <div className="archive-controls">
        <input type="search" aria-label="Search archived chats" placeholder="Search archived chats"
          value={query} onChange={event => { setQuery(event.target.value); setPage(0) }}/>
        <ChatPagination label="Archived chat pages" page={listing.page} offset={listing.offset} total={listing.total} onPage={setPage}/>
      </div>
      {!listing.total && <p className="muted">No chats match your search.</p>}
      <div className="archived-chat-list">
        {listing.items.map(chat => <div className="archived-chat-row" key={chat.id}>
          {renderChat(chat)}
          <button type="button" className="text-button" title={`Restore ${chat.title}`} onClick={() => restore(chat)}>
            <ArchiveRestore size={14}/> Restore
          </button>
        </div>)}
      </div>
    </>}
  </section>
}
