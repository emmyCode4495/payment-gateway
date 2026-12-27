"use client";
import {useQuery,useQueryClient,useMutation} from "@tanstack/react-query";
import {AnimatePresence,motion,animate} from "motion/react";
import {useEffect,useRef,useState} from "react";
import {AreaChart,Area,XAxis,CartesianGrid,Tooltip,ResponsiveContainer} from "recharts";
import {Home,Wallet as WI,CreditCard,Headphones,Users,Package,Link2,Plug,Receipt,Handshake,Code2,Settings,Search,Eye,EyeOff,Bell,PanelLeft,ChevronLeft,ChevronRight,LogOut} from "lucide-react";
import {api,useAuth,signOut,money,Wallet,Tx} from "@/lib/api";
import Auth from "./auth";
import Sheet from "./sheet";
// third value: has a backend endpoint
const NAV=[["Home",Home,1],["Balance",WI,1],["Payments",CreditCard,1],["Resolution center",Headphones,0],["Customers",Users,0],["Products",Package,0],["Payment Links",Link2,0],["Connect",Plug,0],["Billing",Receipt,0],["Partners",Handshake,0],["Developer Portal",Code2,1],["All Settings",Settings,1]] as const;
const sum=(a:Tx[],k:"amount"|"fee"="amount")=>a.reduce((s,x)=>s+Number((x as any)[k]??0),0);
const rise=(i:number)=>({initial:{opacity:0,y:14},animate:{opacity:1,y:0},transition:{delay:i*.07,type:"spring" as const,damping:22}});
function Num({v,c,hide,big=true}:{v:number;c:string;hide:boolean;big?:boolean}){
  const[n,set]=useState(0),from=useRef(0);
  useEffect(()=>{const a=animate(from.current,v,{duration:1,ease:[.16,1,.3,1],onUpdate:x=>{from.current=x;set(x)}});return()=>a.stop()},[v]);
  const[a,b]=money(n,c).split(".");
  return <div className={`${big?"text-4xl":"text-3xl"} mt-2 tracking-tight tabular-nums`}>{hide?"••••••":<>{a}<sup className="ml-0.5 text-base">.{b}</sup></>}</div>}
export default function Page(){const{access}=useAuth();const[ready,set]=useState(false);useEffect(()=>set(true),[]);return !ready?null:access?<Dash/>:<Auth/>}
function Dash(){
  const name=useAuth(s=>s.name)??"",qc=useQueryClient();
  const[tab,setTab]=useState("Home"),[cur,setCur]=useState("NGN"),[act,setAct]=useState<string|null>(null),[i,setI]=useState(0),[span,setSpan]=useState(30),[hide,setHide]=useState(false),[q,setQ]=useState(""),[side,setSide]=useState(true);
  const w=useQuery({queryKey:["w"],queryFn:()=>api<Wallet[]>("/me/wallets")});
  const t=useQuery({queryKey:["t"],queryFn:()=>api<Tx[]>("/me/transactions?limit=100"),refetchInterval:15000});
  const keys=useQuery({queryKey:["k"],queryFn:()=>api<any[]>("/me/api-keys"),enabled:tab==="Developer Portal"});
  const me=useQuery({queryKey:["me"],queryFn:()=>api<any>("/me"),enabled:tab==="All Settings"});
  const pin=useMutation({mutationFn:(b:any)=>api("/me/pin",b,{},true,"PUT")});
  const open=useMutation({mutationFn:()=>api("/me/wallets",{currency_code:cur}),onSuccess:()=>qc.invalidateQueries()});
  const wallet=w.data?.find(x=>x.currency_code===cur),txs=(t.data??[]).filter(x=>x.currency_code===cur);
  const since=Date.now()-span*864e5,ok=txs.filter(x=>x.status==="successful"&&+new Date(x.created_at)>since),dep=ok.filter(x=>x.type==="deposit");
  const days=Array.from({length:span},(_,k)=>{const d=new Date(Date.now()-(span-1-k)*864e5);return{d:d.toLocaleDateString("en-US",{month:"short",day:"numeric"}),v:sum(dep.filter(x=>new Date(x.created_at).toDateString()===d.toDateString()))}});
  const avail=Number(wallet?.available_balance??0),pending=Math.max(0,Number(wallet?.ledger_balance??0)-avail),pct=avail+pending?avail/(avail+pending)*100:0;
  const out=txs.find(x=>x.type==="withdrawal"&&x.status==="successful");
  const at=Math.min(i,Math.max(0,Math.min(txs.length,6)-1)),p=txs[at],count=Math.min(txs.length,6);
  const h=new Date().getHours(),err=w.error??t.error??keys.error??me.error;
  const found=txs.filter(x=>`${x.reference} ${x.description} ${x.type} ${x.status}`.toLowerCase().includes(q.toLowerCase()));
  const item=([n,I,on]:(typeof NAV)[number])=><button key={n} disabled={!on} title={on?n:`${n}: coming soon`} onClick={()=>setTab(n)} className={`relative flex shrink-0 items-center gap-3 rounded-xl px-3 py-2.5 text-sm ${on?"text-slate-700 hover:bg-slate-100":"cursor-not-allowed opacity-35"}`}>
    {tab===n&&<motion.span layoutId="nav" className="absolute inset-0 rounded-xl bg-slate-200/80"/>}<I size={18} className="relative"/>{side&&<span className="relative whitespace-nowrap">{n}</span>}</button>;
  const list=(a:Tx[])=>a.length?a.map((x,k)=><motion.div {...rise(Math.min(k,8))} key={x.id} className="flex items-center gap-3 border-b border-slate-100 py-3 text-sm"><i className="grid size-9 place-items-center rounded-full bg-indigo-50 font-medium uppercase not-italic text-indigo-600">{x.type[0]}</i><div className="flex-1"><p className="font-medium capitalize">{x.description||x.type}</p><p className="text-slate-500">{new Date(x.created_at).toLocaleString()}, {x.status}</p></div><b className={x.type==="deposit"?"text-emerald-600":""}>{hide?"••••":money(x.amount,cur)}</b></motion.div>):<p className="py-4 text-sm text-slate-500">No payments to show.</p>;
  const toggle=<div className="flex rounded-full bg-slate-100 p-1">{[["NGN","🇳🇬"],["USD","🇺🇸"]].map(([c,f])=><button key={c} onClick={()=>{setCur(c);setI(0)}} className="relative px-3 py-1 text-sm">{cur===c&&<motion.span layoutId="cur" className="absolute inset-0 rounded-full bg-white shadow"/>}<span className="relative">{f} {c}</span></button>)}</div>;
  const balance=<motion.section {...rise(1)} className="card"><p className="text-slate-500">Balance</p><Num v={avail+pending} c={cur} hide={hide}/>
    <div className="my-4 h-2 overflow-hidden rounded-full bg-indigo-200"><motion.div className="h-full bg-indigo-600" animate={{width:`${pct}%`}} transition={{duration:1}}/></div>
    <div className="flex gap-4 border-b border-slate-100 pb-4 text-sm text-slate-500"><span><b className="text-indigo-600">●</b> Available</span><span><b className="text-indigo-300">●</b> Pending</span><span className="ml-auto">{hide?"••••":money(avail,cur)}</span></div>
    <div className="mt-4 flex items-center justify-between text-sm"><div><p className="text-slate-500">Last withdrawal</p>{out?(hide?"••••":money(out.amount,cur)):"None yet"}</div><button className="soft" disabled={!wallet} onClick={()=>setAct("Withdraw")}>Withdraw funds</button></div>
    <div className="mt-4 grid grid-cols-2 gap-2"><button className="btn" disabled={!wallet} onClick={()=>setAct("Deposit")}>Deposit</button><button className="soft" disabled={!wallet} onClick={()=>setAct("Send")}>Send money</button></div></motion.section>;
  return <div className="flex min-h-screen">
    <aside className={`sticky top-0 hidden h-screen flex-col gap-1 overflow-y-auto border-r border-slate-200 bg-slate-50 p-3 transition-all duration-300 md:flex ${side?"w-60":"w-[68px]"}`}>
      <div className="mb-4 flex items-center gap-3 rounded-xl border border-slate-200 p-2"><b className="grid size-7 shrink-0 place-items-center rounded-lg bg-indigo-600 text-sm text-white">{name[0]}</b>{side&&<span className="truncate text-sm font-medium">{name}</span>}</div>
      {NAV.slice(0,10).map(item)}<div className="mt-auto flex flex-col gap-1 border-t border-slate-200 pt-3">{NAV.slice(10).map(item)}</div></aside>
    <div className="min-w-0 flex-1">
      <header className="sticky top-0 z-10 flex items-center gap-3 bg-white/80 px-5 py-3 backdrop-blur">
        <button aria-label="Toggle sidebar" className="hidden md:block" onClick={()=>setSide(!side)}><PanelLeft size={20}/></button>
        <label className="ml-auto flex items-center gap-2 rounded-xl bg-slate-100 px-3 py-2 text-slate-500"><Search size={16}/><input className="w-32 bg-transparent text-sm outline-none sm:w-64" placeholder="Search payments" value={q} onChange={e=>{setQ(e.target.value);setTab("Payments")}}/></label>
        <button aria-label="Hide amounts" className="soft !px-2.5" onClick={()=>setHide(!hide)}>{hide?<EyeOff size={18}/>:<Eye size={18}/>}</button>
        <button aria-label="Notifications, coming soon" disabled className="soft !px-2.5"><Bell size={18}/></button>
        <button aria-label="Sign out" className="soft !px-2.5" onClick={()=>{api("/auth/logout",{}).catch(()=>{});qc.clear();signOut()}}><LogOut size={18}/></button></header>
      <nav className="flex gap-1 overflow-x-auto px-3 md:hidden">{NAV.map(item)}</nav>
      <main className="mx-auto max-w-6xl space-y-5 p-5 md:p-8">
        <h1 className="text-3xl tracking-tight">{tab==="Home"?`Good ${h<12?"morning":h<17?"afternoon":"evening"}, ${name.split(" ")[0]}`:tab}</h1>
        {err&&<p className="text-rose-600">{err.message}</p>}
        {w.data&&!wallet&&<div className="card flex items-center justify-between">You have no {cur} wallet yet.<button className="btn" onClick={()=>open.mutate()}>Open wallet</button></div>}
        {tab==="Home"&&<><div className="grid items-start gap-4 lg:grid-cols-3">
          <motion.section {...rise(0)} className="card lg:col-span-2"><div className="flex items-start justify-between"><div><p className="text-slate-500">Revenue</p><Num v={sum(dep)} c={cur} hide={hide}/></div>{toggle}</div>
            <select aria-label="Period" className="mt-2 text-slate-500" value={span} onChange={e=>setSpan(+e.target.value)}>{[7,30,90].map(n=><option key={n} value={n}>Last {n} days</option>)}</select>
            <div className="mt-4 h-72"><ResponsiveContainer><AreaChart data={days}><defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stopColor="#5b5ee6" stopOpacity={.25}/><stop offset="1" stopColor="#5b5ee6" stopOpacity={0}/></linearGradient></defs><CartesianGrid horizontal={false} strokeDasharray="6 6" stroke="#d5d7e0"/><XAxis dataKey="d" axisLine={false} tickLine={false} fontSize={12} interval="preserveStartEnd" minTickGap={500}/><Tooltip formatter={(v:number)=>hide?"••••":money(v,cur)}/><Area dataKey="v" name="Revenue" type="monotone" stroke="#5b5ee6" strokeWidth={2.5} fill="url(#g)" activeDot={{r:6}} animationDuration={1400}/></AreaChart></ResponsiveContainer></div></motion.section>
          <div className="space-y-6">{balance}
            <motion.section {...rise(2)} className="relative"><div className="absolute inset-x-3 -top-3 h-8 rounded-2xl border border-slate-200"/><div className="absolute inset-x-1.5 -top-1.5 h-8 rounded-2xl border border-slate-200 bg-white"/>
              <div className="card relative overflow-hidden shadow-xl shadow-slate-200/60"><div className="flex items-center gap-2 text-slate-500"><span className="mr-auto">Recent payments</span><span className="text-sm tabular-nums">{count?at+1:0} / {count}</span><button aria-label="Previous" className="soft !p-1.5" disabled={!at} onClick={()=>setI(at-1)}><ChevronLeft size={16}/></button><button aria-label="Next" className="soft !p-1.5" disabled={at>=count-1} onClick={()=>setI(at+1)}><ChevronRight size={16}/></button></div>
                <AnimatePresence mode="wait"><motion.div key={p?.id??"none"} initial={{opacity:0,x:30}} animate={{opacity:1,x:0}} exit={{opacity:0,x:-30}} transition={{duration:.18}} className="mt-4 h-28">{p?<><p className="font-medium capitalize">{p.description||p.type}</p><p className="truncate text-sm text-slate-500">{p.reference}</p><p className={`mt-3 text-2xl ${p.type==="deposit"?"text-emerald-700":""}`}>{hide?"••••":money(p.amount,cur)}</p><p className="mt-1 text-sm text-slate-500">{new Date(p.created_at).toLocaleString()}</p></>:<p className="text-sm">{t.isLoading?"Loading payments":"Make a deposit to see it here."}</p>}</motion.div></AnimatePresence></div></motion.section></div></div>
          <h2 className="text-2xl">Overview <span className="text-sm text-slate-500">last {span} days</span></h2>
          <div className="grid gap-4 md:grid-cols-3">{[["Gross volume",sum(dep)],["Net volume",sum(dep)-sum(dep,"fee")]].map(([l,v],k)=><motion.section {...rise(k+3)} key={l} className="card"><p className="text-slate-500">{l}</p><Num big={false} v={v as number} c={cur} hide={hide}/></motion.section>)}
            <section className="card opacity-35"><p>New customers</p><p className="mt-2 text-3xl">—</p><p className="text-sm">Coming soon</p></section></div></>}
        {tab==="Balance"&&<div className="max-w-md space-y-4">{toggle}{balance}</div>}
        {tab==="Payments"&&<section className="card">{toggle}{list(found)}</section>}
        {tab==="Developer Portal"&&<section className="card"><p className="mb-2 text-slate-500">API keys (merchant accounts)</p>{keys.data?.length?keys.data.map(k=><p key={k.id} className="border-b border-slate-100 py-3 text-sm">{k.name??k.prefix??k.id}{k.revoked_at&&" (revoked)"}</p>):<p className="text-sm">{keys.isLoading?"Loading keys":"No API keys to show."}</p>}</section>}
        {tab==="All Settings"&&<div className="grid gap-4 md:grid-cols-2"><section className="card"><p className="text-slate-500">Profile</p><p className="mt-2">{me.data?.full_name??name}</p><p className="text-sm text-slate-500">{me.data?.email}</p></section>
          <form className="card space-y-3" onSubmit={e=>{e.preventDefault();pin.mutate(Object.fromEntries(new FormData(e.currentTarget)))}}><p className="text-slate-500">Transaction PIN</p><input className="in" name="password" type="password" required placeholder="Password"/><input className="in" name="pin" type="password" inputMode="numeric" pattern="\d{4,6}" required placeholder="New PIN"/><button className="btn" disabled={pin.isPending}>Save PIN</button><p className="text-sm">{pin.error?.message??(pin.isSuccess&&"PIN saved")}</p></form></div>}
      </main></div>
    <AnimatePresence>{act&&<Sheet act={act} cur={cur} close={()=>setAct(null)}/>}</AnimatePresence></div>}
