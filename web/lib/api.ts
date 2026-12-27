import {create} from "zustand";
import {persist} from "zustand/middleware";
type S={access?:string;refresh?:string;name?:string};
export const useAuth=create<S>()(persist((): S=>({}),{name:"auth"}));
export const signOut=()=>useAuth.setState({access:undefined,refresh:undefined,name:undefined});
export const save=(d:any)=>useAuth.setState({access:d.access_token,refresh:d.refresh_token,name:d.user?.full_name});
let renewing:Promise<boolean>|null=null;
// one refresh at a time: the backend ends the session if a refresh token is reused
const renew=()=>renewing??=api("/auth/refresh",{refresh_token:useAuth.getState().refresh},{},false)
  .then(d=>(save(d),true),()=>(signOut(),false)).finally(()=>{renewing=null});
export async function api<T=any>(path:string,body?:unknown,headers:Record<string,string>={},retry=true,method?:string):Promise<T>{
  const t=useAuth.getState().access;
  const r=await fetch("/api"+path,{method:method??(body?"POST":"GET"),body:body?JSON.stringify(body):undefined,
    headers:{"Content-Type":"application/json",...(t&&{Authorization:`Bearer ${t}`}),...headers}});
  if(r.status===401&&retry&&t&&await renew())return api(path,body,headers,false,method);
  const j=await r.json().catch(()=>({}));
  if(!r.ok)throw new Error(j.error?.message??j.message??(typeof j.error==="string"?j.error:`Request failed (${r.status})`));
  return j.data;
}
export type Wallet={id:string;currency_code:string;available_balance:string;ledger_balance:string};
export type Tx={id:string;reference:string;type:string;status:string;amount:string;currency_code:string;description?:string;created_at:string};
export const money=(n:number|string,c="NGN")=>new Intl.NumberFormat("en-NG",{style:"currency",currency:c}).format(Number(n));
