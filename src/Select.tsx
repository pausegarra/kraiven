import { ChevronDown } from 'lucide-react'
import type { ComponentPropsWithoutRef } from 'react'

export function Select({ inline = false, ...props }: ComponentPropsWithoutRef<'select'> & { inline?: boolean }) {
  return <span className={`select-control ${inline ? 'select-inline' : 'select-field'}`}>
    <select {...props}/>
    <ChevronDown size={13} aria-hidden="true"/>
  </span>
}
