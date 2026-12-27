"use client";
import {useQueryClient,useMutation} from "@tanstack/react-query";
import {motion} from "motion/react";
import {useState} from "react";
import {api} from "@/lib/api";
export default function Sheet({act,cur,close}:{act:string;cur:string;close:()=>void}){
  const qc=useQueryClient(),[key]=useState(()=>crypto.randomUUID());
  const m=useMutation({mutationFn:(f:Record<string,string>)=>{const{pin,...b}=f;return api(`/me/${{Deposit:"deposits",Withdraw:"withdrawals",Send:"transfers"}[act]}`,{...b,currency_code:cur},{"Idempotency-Key":key,...(pin&&{"X-Transaction-Pin":pin})})},onSuccess:()=>{qc.invalidateQueries();close()}});
  return <motion.div className="fixed inset-0 flex justify-end bg-slate-900/30" initial={{opacity:0}} animate={{opacity:1}} exit={{opacity:0}} onClick={close}>
    <motion.form initial={{x:360}} animate={{x:0}} exit={{x:360}} transition={{type:"spring",damping:28,stiffness:260}} onClick={e=>e.stopPropagation()} onSubmit={e=>{e.preventDefault();m.mutate(Object.fromEntries(new FormData(e.currentTarget)) as any)}} className="w-full max-w-sm space-y-3 bg-white p-6">
      <h2 className="text-xl font-semibold">{act} {cur}</h2>
      <input className="in" name="amount" required pattern="\d+(\.\d{1,2})?" inputMode="decimal" placeholder="Amount"/>
      {act==="Send"&&<><input className="in" name="dest_user_id" required placeholder="Recipient user ID"/><input className="in" name="pin" type="password" required placeholder="Transaction PIN"/></>}
      <input className="in" name="description" placeholder="Note (optional)"/>
      <p className="text-sm text-rose-600">{m.error?.message}</p>
      <button className="btn w-full" disabled={m.isPending}>{m.isPending?"Processing":act}</button>
    </motion.form></motion.div>}
