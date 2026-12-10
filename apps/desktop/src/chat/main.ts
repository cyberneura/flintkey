import { mount } from 'svelte';
import 'bootstrap-icons/font/bootstrap-icons.css';
import '../app.css';
import ChatWindow from './ChatWindow.svelte';

mount(ChatWindow, { target: document.getElementById('app')! });
