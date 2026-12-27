"use client";
import {useForm} from "react-hook-form";
import {z} from "zod";
import {zodResolver} from "@hookform/resolvers/zod";
import {useState} from "react";
import {motion} from "motion/react";
import {api,save} from "@/lib/api";
const schema=z.object({email:z.string().email("Enter a valid email"),password:z.string().min(8,"At least 8 characters"),full_name:z.string().optional(),code:z.string().optional()});
export default function Auth(){
  const[mode,setMode]=useState<"login"|"register"|"verify"|"2fa">("login");
  const[msg,setMsg]=useState(""),[challenge,setC]=useState("");
  const{register:f,handleSubmit,formState:{errors,isSubmitting}}=useForm<z.infer<typeof schema>>({resolver:zodResolver(schema)});
  const go=handleSubmit(async v=>{setMsg("");try{
    if(mode==="register"){const d=await api("/auth/register",{...v,account_type:"merchant"});setMode("verify");setMsg(d.dev_code?`Dev code: ${d.dev_code}`:"Check your email for the code");return}
    if(mode==="verify"){await api("/auth/verify-email",{email:v.email,code:v.code});setMode("login");setMsg("Email verified. Sign in.");return}
    const d=mode==="2fa"?await api("/auth/login/2fa",{challenge_token:challenge,code:v.code}):await api("/auth/login",v);
    if(d.two_factor_required){setC(d.challenge_token);setMode("2fa")}else save(d);
  }catch(e:any){setMsg(e.message)}});
  return <main className="grid min-h-screen place-items-center p-6"><motion.form layout onSubmit={go} className="card w-full max-w-sm space-y-3">
    <h1 className="text-2xl font-semibold">{{login:"Sign in",register:"Create account",verify:"Verify email","2fa":"Two-step code"}[mode]}</h1>
    {mode==="register"&&<input className="in" placeholder="Full name" {...f("full_name")}/>}
    <input className="in" placeholder="Email" {...f("email")}/>
    <input className="in" type="password" placeholder="Password" {...f("password")}/>
    {(mode==="verify"||mode==="2fa")&&<input className="in" placeholder="6-digit code" {...f("code")}/>}
    <p role="alert" className="text-sm text-rose-600">{errors.email?.message??errors.password?.message??msg}</p>
    <button className="btn w-full" disabled={isSubmitting}>Continue</button>
    <button type="button" className="text-sm text-slate-500" onClick={()=>setMode(mode==="login"?"register":"login")}>{mode==="login"?"Create an account":"Back to sign in"}</button>
  </motion.form></main>}
