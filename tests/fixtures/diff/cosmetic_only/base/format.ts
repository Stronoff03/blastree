import {parse,format} from './dates'
import {Money} from './money'

export function summary(order){
  const when=format(parse(order.date))
  return {id:order.id,total:new Money(order.total),when:when,}
}
